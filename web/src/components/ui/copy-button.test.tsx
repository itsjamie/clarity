import { act, fireEvent, render, screen } from '@testing-library/react';

import { CopyButton } from './copy-button';

const writeText = vi.fn<(text: string) => Promise<void>>();
const button = (name = 'Copy link') => screen.getByRole('button', { name });
/** Presses it and waits for the clipboard to answer. */
const copy = () => act(async () => { fireEvent.click(button()); await Promise.resolve(); });

beforeEach(() => {
  vi.useFakeTimers();
  writeText.mockReset().mockResolvedValue();
  vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText } } }));
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('CopyButton', () => {
  it('copies, says so for two seconds, and keeps its name', async () => {
    render(<CopyButton value="https://clarity.test/r/1" label="Copy link" />);
    await copy();
    expect(writeText).toHaveBeenCalledExactlyOnceWith('https://clarity.test/r/1');
    expect(screen.getByRole('status')).toHaveTextContent('Copied to clipboard');
    expect(button()).toBeVisible();
    act(() => { vi.advanceTimersByTime(1_999); });
    expect(screen.getByRole('status')).toHaveTextContent('Copied to clipboard');
    act(() => { vi.advanceTimersByTime(1); });
    expect(screen.getByRole('status')).toBeEmptyDOMElement();
  });

  it('offers the text to copy by hand where the browser refuses', async () => {
    writeText.mockRejectedValue(new DOMException('Not allowed', 'NotAllowedError'));
    render(<CopyButton value="CLR-7K2M" label="Copy link" />);
    await copy();
    const text = screen.getByRole<HTMLInputElement>('textbox', { name: 'Text to copy' });
    expect(text).toHaveFocus();
    expect(text).toHaveValue('CLR-7K2M');
    expect(text.value.slice(text.selectionStart!, text.selectionEnd!)).toBe('CLR-7K2M');
    expect(screen.getByRole('status')).toBeEmptyDOMElement();
    fireEvent.keyDown(text, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(button()).toHaveFocus();
  });

  it('shows a secret as dots where it has to be copied by hand', async () => {
    writeText.mockRejectedValue(new DOMException('Not allowed', 'NotAllowedError'));
    render(<CopyButton value="https://clarity.test/r/1#key" label="Copy link" secret />);
    await copy();
    const text = screen.getByRole('textbox', { name: 'Text to copy' });
    expect(text).toHaveValue('https://clarity.test/r/1#key');
    expect(text.closest('.ui-copy__secret')).not.toBeNull();
  });

  it('never confirms a value that has been replaced', async () => {
    let answer = () => {};
    writeText.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const { rerender } = render(<CopyButton value="old" label="Copy link" />);
    await copy();
    rerender(<CopyButton value="new" label="Copy link" />);
    await act(async () => { answer(); await Promise.resolve(); });
    expect(screen.getByRole('status')).toBeEmptyDOMElement();
  });

  it('can look like an icon or like the text itself', () => {
    const { rerender } = render(<CopyButton value="CLR-7K2M" label="Copy friend code" look="icon" />);
    expect(button('Copy friend code')).toBeVisible();
    rerender(<CopyButton value="CLR-7K2M" label="Copy friend code" look="text">CLR-7K2M</CopyButton>);
    expect(button('Copy friend code')).toHaveTextContent('CLR-7K2M');
    rerender(<CopyButton value="CLR-7K2M" label="Copy friend code">Copy</CopyButton>);
    expect(button('Copy friend code')).toHaveTextContent(/^Copy/u);
    expect(button('Copy friend code')).not.toHaveTextContent('friend');
  });

  it('cannot be pressed while disabled', () => {
    render(<CopyButton value="" label="Copy link" disabled />);
    fireEvent.click(button());
    expect(button()).toBeDisabled();
    expect(writeText).not.toHaveBeenCalled();
  });
});
