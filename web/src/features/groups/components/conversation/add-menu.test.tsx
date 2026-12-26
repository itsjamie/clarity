import { render, screen } from '@testing-library/react';
import { pick } from '@/testing/app';
import { press } from '@/testing/press';
import { AddMenu } from './add-menu';

const onFile = vi.fn();
const plus = () => screen.getByRole('button');

it('asks for a file at once where nothing can be recorded', () => {
  render(<AddMenu full={false} disabled={false} onFile={onFile} />);
  expect(plus()).toHaveAccessibleName('Attach a file');
  press(plus());
  expect(onFile).toHaveBeenCalledOnce();
});

it('offers only what this device and the server can do', () => {
  const onVoice = vi.fn();
  const { rerender } = render(<AddMenu full={false} disabled={false} onFile={onFile} onVoice={onVoice} />);
  expect(plus()).toHaveAccessibleName('Attach or record');
  press(plus());
  expect(screen.getAllByRole('menuitem').map(item => item.textContent)).toEqual(['Attach a file', 'Record a voice message']);
  press(plus());
  rerender(<AddMenu full={false} disabled={false} onFile={onFile} onVoice={onVoice} onScreen={vi.fn()} />);
  pick('Record a voice message', plus());
  expect(onVoice).toHaveBeenCalledOnce();
});

it('records nothing over a file that waits, and says why', () => {
  const onVoice = vi.fn();
  render(<AddMenu full disabled={false} onFile={onFile} onVoice={onVoice} />);
  pick('Record a voice message Send or remove your file first', plus());
  expect(onVoice).not.toHaveBeenCalled();
  expect(screen.getByRole('menuitem', { name: 'Attach a file' })).not.toHaveAttribute('aria-disabled');
});
