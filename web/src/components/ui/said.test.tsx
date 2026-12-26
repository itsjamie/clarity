import { createRef } from 'react';
import { act, render, screen } from '@testing-library/react';

import { Said, type Say } from './said';

it('says what it is told, and the same again as something new', () => {
  const say = createRef<Say>();
  render(<Said ref={say} />);
  const region = screen.getByRole('status');
  expect(region).toHaveTextContent('');
  act(() => say.current!('Rocket added.'));
  expect(region).toHaveTextContent('Rocket added.');
  const first = region.firstChild;
  act(() => say.current!('Rocket added.'));
  expect(region).toHaveTextContent('Rocket added.');
  expect(region.firstChild).not.toBe(first);
});
