import { fireEvent, render, screen } from '@testing-library/react';

import { Segmented } from './segmented';

const options = [
  { value: 'text', label: 'Sharp text' },
  { value: 'motion', label: 'Smooth motion' },
  { value: 'both', label: 'Both', disabled: true },
] as const;

describe('Segmented', () => {
  it('is one choice with a name', () => {
    render(<Segmented label="Optimize for" value="motion" options={options} onChange={() => {}} />);
    expect(screen.getByRole('radiogroup', { name: 'Optimize for' })).toBeVisible();
    expect(screen.getByRole('radio', { name: 'Sharp text' })).not.toBeChecked();
    expect(screen.getByRole('radio', { name: 'Smooth motion' })).toBeChecked();
  });

  it('reports what is chosen', () => {
    const choose = vi.fn();
    render(<Segmented label="Optimize for" value="motion" options={options} onChange={choose} />);
    fireEvent.click(screen.getByRole('radio', { name: 'Sharp text' }));
    expect(choose).toHaveBeenCalledExactlyOnceWith('text');
  });

  it('does not offer a disabled option', () => {
    const choose = vi.fn();
    render(<Segmented label="Optimize for" value="motion" options={options} onChange={choose} />);
    screen.getByRole('radio', { name: 'Both' }).click();
    expect(screen.getByRole('radio', { name: 'Both' })).toBeDisabled();
    expect(choose).not.toHaveBeenCalled();
  });

  it('keeps apart from another one on the page, so the arrow keys stay in each', () => {
    render(
      <>
        <Segmented label="Mine" value="text" options={options} onChange={() => {}} />
        <Segmented label="Theirs" value="text" options={options} onChange={() => {}} />
      </>,
    );
    const names = screen.getAllByRole<HTMLInputElement>('radio').map((radio) => radio.name);
    expect(new Set(names).size).toBe(2);
    expect(screen.getAllByRole('radio', { checked: true })).toHaveLength(2);
  });

  it('can be disabled as a whole', () => {
    render(<Segmented label="Optimize for" value="text" options={options} disabled onChange={() => {}} />);
    for (const radio of screen.getAllByRole('radio')) expect(radio).toBeDisabled();
  });
});
