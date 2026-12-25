import { fireEvent, render, screen } from '@testing-library/react';

import { Switch } from './switch';

const change = vi.fn();
const toggle = () => screen.getByRole<HTMLInputElement>('switch', { name: 'Show me as online' });

afterEach(() => vi.clearAllMocks());

describe('Switch', () => {
  it('is named by its label alone, and described by the line under it', () => {
    render(<Switch checked onChange={change} label="Show me as online" description="To people in this group." />);
    expect(toggle()).toBeChecked();
    expect(toggle()).toHaveAccessibleDescription('To people in this group.');
  });

  it('asks for the other state, and shows it once its owner agrees', () => {
    render(<Switch checked={false} onChange={change} label="Show me as online" />);
    fireEvent.click(toggle());
    expect(change).toHaveBeenCalledExactlyOnceWith(true);
    expect(toggle()).not.toBeChecked();
  });

  it('changes from anywhere on its line', () => {
    render(<Switch checked onChange={change} label="Show me as online" />);
    fireEvent.click(screen.getByText('Show me as online'));
    expect(change).toHaveBeenCalledExactlyOnceWith(false);
  });

  it('does nothing while disabled', () => {
    render(<Switch checked disabled onChange={change} label="Show me as online" />);
    toggle().click();
    screen.getByText('Show me as online').click();
    expect(toggle()).toBeDisabled();
    expect(change).not.toHaveBeenCalled();
  });

  it('keeps focus and ignores presses while a change is on its way', () => {
    const { rerender } = render(<Switch checked onChange={change} label="Show me as online" />);
    toggle().focus();
    rerender(<Switch checked busy onChange={change} label="Show me as online" />);
    fireEvent.click(toggle());
    expect(toggle()).toHaveFocus();
    expect(toggle()).toBeChecked();
    expect(toggle()).toHaveAttribute('aria-busy', 'true');
    expect(change).not.toHaveBeenCalled();
  });
});
