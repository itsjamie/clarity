import { useState } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';

import { applyKitStyles } from '@/testing/kit-styles';

import { Field, SearchInput, Select, TextArea, TextInput } from './field';
import { MessageBox } from './message-box';

describe('Field', () => {
  it('names its control and describes it with the hint', () => {
    render(<Field label="Your name" hint="Friends see this.">{(control) => <TextInput {...control} />}</Field>);
    const input = screen.getByRole('textbox', { name: 'Your name' });
    expect(input).toHaveAccessibleDescription('Friends see this.');
    expect(input).toBeValid();
  });

  it('reads an error out, as something new in place of the hint', () => {
    const field = (error?: string) => (
      <Field label="Group code" hint="Ask a member for it." error={error}>
        {(control) => <TextInput {...control} mono />}
      </Field>
    );
    const { rerender } = render(field());
    expect(screen.queryByRole('alert')).toBeNull();
    const hint = screen.getByText('Ask a member for it.');
    rerender(field('This code has expired. Ask for a new one.'));
    expect(screen.getByRole('alert')).toHaveTextContent('This code has expired. Ask for a new one.');
    expect(hint).not.toBeInTheDocument();
    const input = screen.getByRole('textbox', { name: 'Group code' });
    expect(input).toBeInvalid();
    expect(input).toHaveAccessibleDescription('This code has expired. Ask for a new one.');
    expect(screen.queryByText('Ask a member for it.')).toBeNull();
  });

  it('works with every kind of control', () => {
    render(
      <>
        <Field label="Expires">{(control) => <Select {...control}><option>1 day</option></Select>}</Field>
        <Field label="About">{(control) => <TextArea {...control} value="" onChange={() => {}} />}</Field>
      </>,
    );
    expect(screen.getByRole('combobox', { name: 'Expires' })).toHaveValue('1 day');
    expect(screen.getByRole('textbox', { name: 'About' })).toBeVisible();
  });
});

describe('TextArea', () => {
  /** jsdom has no layout, so this adds up what makes one line as tall as it is. */
  function heightOfOneLine(text: HTMLElement): number {
    const add = (element: Element, ...sizes: string[]) => sizes
      .map((size) => parseFloat(getComputedStyle(element).getPropertyValue(size)))
      .reduce((sum, size) => sum + size, 0);
    return add(text, 'padding-top', 'line-height', 'padding-bottom') +
      add(text.parentElement!, 'border-top-width', 'border-bottom-width');
  }

  it('starts at one line and keeps a copy of its text to grow with', () => {
    render(<TextArea aria-label="Message" autoGrow maxRows={6} value={'one\ntwo'} onChange={() => {}} />);
    const text = screen.getByRole('textbox', { name: 'Message' });
    expect(text).toHaveAttribute('rows', '1');
    expect(text.parentElement).toHaveAttribute('data-text', 'one\ntwo');
    expect(text.parentElement).toHaveStyle({ '--ui-max-rows': '6' });
  });

  it.each([
    ['a mouse', { touch: false, height: 40 }],
    ['a finger', { touch: true, height: 48 }],
  ])('is as tall as a text field for %s while it has one line', (_, { touch, height }) => {
    applyKitStyles({ touch });
    render(
      <>
        <TextInput aria-label="Name" />
        <TextArea aria-label="About" rows={1} value="" onChange={() => {}} />
        <TextArea aria-label="Message" autoGrow value="" onChange={() => {}} />
      </>,
    );
    expect(screen.getByLabelText('Name').parentElement).toHaveStyle({ height: `${height}px` });
    expect(heightOfOneLine(screen.getByLabelText('About'))).toBe(height);
    expect(heightOfOneLine(screen.getByLabelText('Message'))).toBe(height);
  });

  it.each([
    ['a mouse', { touch: false, height: 32 }],
    ['a finger', { touch: true, height: 44 }],
  ])('is as tall as the button beside it in a message box, and enough for %s', (_, { touch, height }) => {
    applyKitStyles({ touch });
    const box = (ready: boolean) => <MessageBox ready={ready}><TextArea aria-label="Message" bare autoGrow value="" onChange={() => {}} /></MessageBox>;
    const { rerender } = render(box(true));
    expect(heightOfOneLine(screen.getByRole('textbox'))).toBe(height);
    expect(screen.getByRole('button', { name: 'Send' })).toHaveStyle({ height: `${height}px` });
    // There is no button that does nothing.
    rerender(box(false));
    expect(screen.queryByRole('button')).toBeNull();
  });
});

describe('SearchInput', () => {
  function Search() {
    const [text, setText] = useState('');
    return <SearchInput label="Search messages" value={text} onChange={setText} />;
  }

  it('is emptied by a button that appears with the text, and keeps focus', () => {
    render(<Search />);
    const search = screen.getByRole('searchbox', { name: 'Search messages' });
    expect(screen.queryByRole('button', { name: 'Clear search' })).toBeNull();
    fireEvent.change(search, { target: { value: 'pasta' } });
    expect(search).toHaveValue('pasta');
    const clear = screen.getByRole('button', { name: 'Clear search' });
    clear.focus();
    fireEvent.click(clear);
    expect(search).toHaveValue('');
    expect(search).toHaveFocus();
  });

  it('has one button that closes it when it is not always there', () => {
    const close = vi.fn();
    render(<SearchInput label="Search messages" value="pasta" onChange={vi.fn()} onClose={close} />);
    fireEvent.click(screen.getByRole('button'));
    expect(close).toHaveBeenCalledOnce();
  });

  it('leaves Esc to whatever it belongs to', () => {
    const leave = vi.fn<(key: string) => void>();
    render(<div onKeyDown={(event) => leave(event.key)}><Search /></div>);
    expect(fireEvent.keyDown(screen.getByRole('searchbox'), { key: 'Escape' })).toBe(true);
    expect(leave).toHaveBeenCalledExactlyOnceWith('Escape');
  });
});
