import { act, render, screen } from '@testing-library/react';
import { useKeptFocus } from './use-kept-focus';

function Shell({ rows }: { rows: string[] }) {
  useKeptFocus();
  return <main><h1 tabIndex={-1}>Channels</h1>{rows.map(row => <button key={row}>{row}</button>)}</main>;
}

const settled = () => act(() => new Promise(done => setTimeout(done, 80)));

it('gives focus to the heading of the pane when the control that had it goes away', async () => {
  const { rerender } = render(<Shell rows={['general', 'plans']} />);
  screen.getByRole('button', { name: 'plans' }).focus();
  rerender(<Shell rows={['general']} />);
  await settled();
  expect(screen.getByRole('heading')).toHaveFocus();
});

it('stays with what is around the control, such as its message, as long as that is there', async () => {
  function Channel({ reacted, here = true }: { reacted: boolean; here?: boolean }) {
    useKeptFocus();
    return <main><h1 tabIndex={-1}>general</h1>
      {here && <article tabIndex={-1}><p>Hello</p>{reacted && <ul><li><button>Like</button></li></ul>}</article>}</main>;
  }
  const { rerender } = render(<Channel reacted />);
  screen.getByRole('button', { name: 'Like' }).focus();
  rerender(<Channel reacted={false} />);
  await settled();
  expect(screen.getByRole('article')).toHaveFocus();
  rerender(<Channel reacted={false} here={false} />);
  await settled();
  expect(screen.getByRole('heading')).toHaveFocus();
});

it('leaves focus alone when something else took it, or when the user dropped it', async () => {
  const { rerender } = render(<Shell rows={['general', 'plans', 'ideas']} />);
  screen.getByRole('button', { name: 'plans' }).focus();
  rerender(<Shell rows={['general', 'ideas']} />);
  screen.getByRole('button', { name: 'general' }).focus();
  await settled();
  expect(screen.getByRole('button', { name: 'general' })).toHaveFocus();

  const ideas = screen.getByRole('button', { name: 'ideas' });
  ideas.focus();
  ideas.blur();
  await settled();
  rerender(<Shell rows={['general']} />);
  await settled();
  expect(document.body).toHaveFocus();
});
