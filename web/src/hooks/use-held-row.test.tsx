import { useState } from 'react';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { ConfirmDialog } from '@/components/ui/dialog';
import { MenuItem } from '@/components/ui/menu';
import { NavRow } from '@/components/ui/nav-row';
import { press } from '@/testing/press';
import { useHeldRow } from './use-held-row';

function Friend({ name }: { name: string }) {
  const [asking, ask] = useState(false);
  return <>
    <NavRow label={name} menu={<MenuItem onSelect={() => ask(true)}>Remove</MenuItem>} />
    {asking && <ConfirmDialog danger title={'Remove ' + name + '?'} body="You can add them again." confirm="Remove"
      onConfirm={() => undefined} onCancel={() => ask(false)} />}
  </>;
}

/** People in two lists, by whether they are here. */
function People({ here }: { here: string[] }) {
  const { held, hold } = useHeldRow<{ code?: string; online: boolean }>({ online: true });
  const list = (online: boolean) => <ul aria-label={online ? 'Online' : 'Offline'}>
    {['Ann', 'Zoe'].filter(name => (name === held.code ? held.online : here.includes(name)) === online)
      .map(name => <li key={name} aria-label={name} {...hold({ code: name, online })}><Friend name={name} /></li>)}
  </ul>;
  return <><h1 tabIndex={-1}>People</h1>{list(true)}{list(false)}</>;
}

const listed = (list: string) => within(screen.getByRole('list', { name: list })).queryAllByRole('listitem').map(row => row.ariaLabel);
const options = (name: string) => screen.getByRole('button', { name: 'Options for ' + name });
const both = ['Ann', 'Zoe'];

it('keeps the row of an open menu, and of the question that follows, until the focus moves on', () => {
  const { rerender } = render(<People here={both} />);
  press(options('Ann'));
  const menu = screen.getByRole('menu');
  rerender(<People here={['Zoe']} />);
  expect(menu).toBeVisible();
  expect(listed('Online')).toEqual(both);
  press(screen.getByRole('menuitem', { name: 'Remove' }));
  const question = screen.getByRole('dialog', { name: 'Remove Ann?' });
  // A press on its words takes the focus from its buttons.
  press(screen.getByText('You can add them again.'));
  expect(document.body).toHaveFocus();
  expect(question).toBeVisible();
  press(screen.getByRole('button', { name: 'Cancel' }));
  expect(options('Ann')).toHaveFocus();
  expect(listed('Online')).toEqual(both);
  act(() => options('Zoe').focus());
  expect(listed('Offline')).toEqual(['Ann']);
});

it('lets go of a row that only a mouse was at, once the mouse leaves', () => {
  // Here every focus is a visible one. A browser shows none after a mouse.
  const { matches } = Element.prototype;
  const shown = vi.spyOn(Element.prototype, 'matches').mockImplementation(function (this: Element, selectors) {
    return selectors !== ':focus-visible' && matches.call(this, selectors);
  });
  onTestFinished(() => shown.mockRestore());
  const { rerender } = render(<People here={both} />);
  press(options('Ann'));
  // It may cross another row on the way to the menu.
  fireEvent.pointerOver(options('Zoe'));
  rerender(<People here={['Zoe']} />);
  expect(listed('Online')).toEqual(both);
  press(options('Ann'));
  expect(screen.queryByRole('menu')).toBeNull();
  expect(options('Ann')).toHaveFocus();
  fireEvent.pointerOver(screen.getByText('Ann'));
  expect(listed('Online')).toEqual(both);
  fireEvent.pointerOver(options('Zoe'));
  expect(listed('Offline')).toEqual(['Ann']);
});

it('stays with the keyboard, whatever the mouse does, and in a window without focus', () => {
  const { rerender } = render(<People here={both} />);
  act(() => options('Ann').focus());
  rerender(<People here={['Zoe']} />);
  fireEvent.pointerOver(options('Zoe'));
  expect(listed('Online')).toEqual(both);
  // The focus event of a window that is left names nothing that gets it instead.
  fireEvent.blur(options('Ann'));
  expect(listed('Online')).toEqual(both);
  act(() => options('Ann').blur());
  expect(listed('Offline')).toEqual(['Ann']);
});
