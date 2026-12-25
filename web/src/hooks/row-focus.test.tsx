import { act, render, screen } from '@testing-library/react';
import { setMedia, TOUCH } from '@/testing/media';
import { keepFocusInRows } from './row-focus';

const List = ({ rows }: { rows: string[] }) => <>
  <button>Elsewhere</button>
  <div ref={keepFocusInRows}>{rows.map(row => <p key={row}>{row}<button>{'Unban ' + row}</button></p>)}</div>
</>;
const button = (name: string) => screen.getByRole('button', { name });
const settled = () => act(() => Promise.resolve());

it('moves on to the next row when the one with the focus goes away, and to the last one after that', async () => {
  const { rerender } = render(<List rows={['Ann', 'Ben', 'Cleo']} />);
  button('Unban Ben').focus();
  rerender(<List rows={['Ann', 'Cleo']} />);
  await settled();
  expect(button('Unban Cleo')).toHaveFocus();
  rerender(<List rows={['Ann']} />);
  await settled();
  expect(button('Unban Ann')).toHaveFocus();
  rerender(<List rows={[]} />);
  await settled();
  expect(document.body).toHaveFocus();
});

it('goes back to the search after the only row that it found, but not where that opens a keyboard on the screen', async () => {
  const Found = ({ rows }: { rows: string[] }) => <section><span><input role="searchbox" /></span><List rows={rows} /></section>;
  const { rerender } = render(<Found rows={['Ann']} />);
  button('Unban Ann').focus();
  rerender(<Found rows={[]} />);
  await settled();
  expect(screen.getByRole('searchbox')).toHaveFocus();
  setMedia(TOUCH);
  rerender(<Found rows={['Ben']} />);
  button('Unban Ben').focus();
  rerender(<Found rows={[]} />);
  await settled();
  expect(document.body).toHaveFocus();
});

it('leaves the focus alone when another row goes, when the rows change places, or when it is elsewhere', async () => {
  const { rerender } = render(<List rows={['Ann', 'Ben', 'Cleo']} />);
  button('Unban Ben').focus();
  rerender(<List rows={['Ben', 'Cleo']} />);
  await settled();
  expect(button('Unban Ben')).toHaveFocus();
  button('Elsewhere').focus();
  rerender(<List rows={['Cleo', 'Dan']} />);
  await settled();
  expect(button('Elsewhere')).toHaveFocus();
  rerender(<List rows={['Dan', 'Cleo']} />);
  await settled();
  expect(button('Elsewhere')).toHaveFocus();
});

it('leaves it alone after the user dropped it', async () => {
  const { rerender } = render(<List rows={['Ann', 'Ben']} />);
  button('Unban Ann').focus();
  button('Unban Ann').blur();
  await settled();
  rerender(<List rows={['Ben']} />);
  await settled();
  expect(document.body).toHaveFocus();
});
