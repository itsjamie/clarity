import { createRef, type FormEvent } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';

import { applyKitStyles } from '@/testing/kit-styles';
import { press } from '@/testing/press';

import { Badge } from './badge';
import { Button, ButtonLink, IconButton } from './button';

describe('Button', () => {
  it('is named by its label, not by its icons', () => {
    render(<Button icon="plus" iconEnd="chevron-down">Create</Button>);
    expect(screen.getByRole('button')).toHaveAccessibleName('Create');
  });

  it('submits a form only when told to', () => {
    const submit = vi.fn((event: FormEvent) => event.preventDefault());
    render(<form onSubmit={submit}><Button>Preview</Button><Button type="submit">Save</Button></form>);
    fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
    expect(submit).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(submit).toHaveBeenCalledOnce();
  });

  it('cannot be pressed while disabled', () => {
    const press = vi.fn();
    render(<Button disabled onClick={press}>Create</Button>);
    fireEvent.click(screen.getByRole('button'));
    expect(screen.getByRole('button')).toBeDisabled();
    expect(press).not.toHaveBeenCalled();
  });

  it('keeps its name and focus while busy, but ignores presses', () => {
    // They hide the label behind the spinner.
    applyKitStyles();
    const press = vi.fn();
    const submit = vi.fn();
    const create = (busy: boolean) => (
      <form onSubmit={submit}><Button type="submit" busy={busy} onClick={press}>Create</Button></form>
    );
    const { rerender } = render(create(false));
    const button = screen.getByRole('button');
    button.focus();
    rerender(create(true));
    fireEvent.click(button);
    expect(button).toHaveAccessibleName('Create');
    expect(button).toHaveFocus();
    expect(button).toHaveAttribute('aria-busy', 'true');
    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(press).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });

  it('says whether it is on, but only as a toggle', () => {
    const { rerender } = render(<Button>Pointers</Button>);
    expect(screen.getByRole('button')).not.toHaveAttribute('aria-pressed');
    rerender(<Button pressed={false}>Pointers</Button>);
    expect(screen.getByRole('button', { pressed: false })).toBeVisible();
    rerender(<Button pressed>Pointers</Button>);
    expect(screen.getByRole('button', { pressed: true })).toBeVisible();
  });

  it('gives its element to a ref', () => {
    const ref = createRef<HTMLButtonElement>();
    render(<Button ref={ref}>Create</Button>);
    expect(ref.current).toBe(screen.getByRole('button'));
  });
});

describe('ButtonLink', () => {
  it('is a link that looks like a button', () => {
    render(
      <MemoryRouter>
        <Routes>
          <Route path="/" element={<ButtonLink to="/friends" icon="people">Friends</ButtonLink>} />
          <Route path="/friends" element={<h1>Your friends</h1>} />
        </Routes>
      </MemoryRouter>,
    );
    expect(screen.queryByRole('button')).toBeNull();
    fireEvent.click(screen.getByRole('link', { name: 'Friends' }));
    expect(screen.getByRole('heading', { name: 'Your friends' })).toBeVisible();
  });
});

describe('IconButton', () => {
  it('has a name and tells its shortcut', () => {
    render(<IconButton icon="search" label="Search messages" shortcut="Ctrl F" />);
    const button = screen.getByRole('button', { name: 'Search messages' });
    expect(button).toHaveAttribute('aria-keyshortcuts', 'Control+F');
  });

  it('keeps its name when toggled', () => {
    const { rerender } = render(<IconButton icon="mic" label="Mute" pressed={false} />);
    expect(screen.getByRole('button', { name: 'Mute', pressed: false })).toBeVisible();
    rerender(<IconButton icon="mic-off" label="Mute" variant="danger" pressed />);
    expect(screen.getByRole('button', { name: 'Mute', pressed: true })).toBeVisible();
  });

  it('is described by its badge, so the name stays the same', () => {
    render(<IconButton icon="chat" label="Chat" badge={<Badge count={3} />} />);
    expect(screen.getByRole('button', { name: 'Chat' })).toHaveAccessibleDescription('3 unread');
  });

  it('ignores presses while busy', () => {
    const press = vi.fn();
    render(<IconButton icon="refresh" label="Try again" busy onClick={press} />);
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(screen.getByRole('button')).toHaveAttribute('aria-busy', 'true');
    expect(press).not.toHaveBeenCalled();
  });

  it.each(['disabled', 'busy'])('starts nothing while %s, but keeps focus and says so', (state) => {
    const started = vi.fn<(what: string) => void>();
    const send = (props = {}) => (
      <form onSubmit={() => started('submit')} onClick={() => started('press on what is around it')}>
        <IconButton
          type="submit" icon="arrow-up" label="Send" {...props}
          onClick={() => started('click')}
          onPointerDown={() => started('hold')}
          onKeyDown={() => started('key')}
        />
      </form>
    );
    const { rerender } = render(send());
    const button = screen.getByRole('button', { name: 'Send' });
    button.focus();
    rerender(send({ [state]: true }));
    press(button);
    fireEvent.keyDown(button, { key: 'ArrowDown' });
    // Enter in a field of the form clicks its button.
    fireEvent.click(button);
    expect(started).not.toHaveBeenCalled();
    expect(button).toHaveFocus();
    expect(button).toHaveAttribute('aria-disabled', 'true');
  });

  it('lets a hold end that began before it was disabled', () => {
    const release = vi.fn();
    const { rerender } = render(<IconButton icon="mic" label="Hold to talk" onPointerUp={release} />);
    fireEvent.pointerDown(screen.getByRole('button'));
    rerender(<IconButton icon="mic" label="Hold to talk" onPointerUp={release} disabled />);
    fireEvent.pointerUp(screen.getByRole('button'));
    expect(release).toHaveBeenCalledOnce();
  });

  it('leaves focus in the text when it is pressed while disabled', () => {
    render(<><input aria-label="Message" /><IconButton icon="arrow-up" label="Send" disabled /></>);
    screen.getByLabelText('Message').focus();
    press(screen.getByRole('button', { name: 'Send' }));
    expect(screen.getByLabelText('Message')).toHaveFocus();
  });
});
