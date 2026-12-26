import { useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { press } from '@/testing/press';

import { ConfirmDialog } from './dialog';
import { MenuItem } from './menu';
import { NavRow } from './nav-row';

/** A friend who can be removed. */
function Friend({ name }: { name: string }) {
  const [asking, ask] = useState(false);
  return (
    <div>
      <NavRow
        label={name}
        menu={
          <>
            <MenuItem onSelect={() => undefined}>Message</MenuItem>
            <MenuItem danger onSelect={() => ask(true)}>Remove</MenuItem>
          </>
        }
      />
      {asking && (
        <ConfirmDialog danger title={`Remove ${name}?`} body="You can add them again." confirm="Remove"
          onConfirm={() => undefined} onCancel={() => ask(false)} />
      )}
    </div>
  );
}

const list = (...names: string[]) => <>{names.map((name) => <Friend key={name} name={name} />)}</>;
const options = (name: string) => screen.getByRole('button', { name: `Options for ${name}` });
const settled = () => act(() => Promise.resolve());

it('keeps a menu open, with the focus where it was, when the row under it moves', async () => {
  const { rerender } = render(list('Ann', 'Zoe'));
  options('Ann').focus();
  fireEvent.click(options('Ann'));
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
  const menu = screen.getByRole('menu', { name: 'Options for Ann' });
  rerender(list('Zoe', 'Ann'));
  await settled();
  expect(menu).toBeVisible();
  expect(screen.getByRole('menuitem', { name: 'Remove' })).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  expect(menu).not.toBeInTheDocument();
  expect(options('Ann')).toHaveFocus();
});

it('keeps a question on top when the row that asks it moves', async () => {
  const { rerender } = render(list('Ann', 'Zoe'));
  options('Ann').focus();
  fireEvent.click(options('Ann'));
  press(screen.getByRole('menuitem', { name: 'Remove' }));
  const question = screen.getByRole('dialog', { name: 'Remove Ann?' });
  expect(question.matches(':modal')).toBe(true);
  rerender(list('Zoe', 'Ann'));
  await settled();
  expect(question.matches(':modal')).toBe(true);
  expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  expect(question).not.toBeInTheDocument();
  expect(options('Ann')).toHaveFocus();
});
