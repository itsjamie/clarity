import { useRef, useState, type ComponentProps, type FormEvent } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';

import { press } from '@/testing/press';

import { Button } from './button';
import { ConfirmDialog, Dialog } from './dialog';
import { Field, TextArea, TextInput } from './field';
import { Menu, MenuItem } from './menu';
import { Segmented } from './segmented';

const close = vi.fn();
const create = vi.fn();
const type = (key: string, init = {}) => fireEvent.keyDown(document.activeElement!, { key, ...init });
const button = (name: string) => screen.getByRole('button', { name });

afterEach(() => vi.clearAllMocks());

const footer = (
  <>
    <Button size="lg" onClick={close}>Cancel</Button>
    <Button size="lg" variant="primary" onClick={create}>Create</Button>
  </>
);
const name = <Field label="Name">{(control) => <TextInput {...control} />}</Field>;

/** A page with a button that opens the dialog. */
function Page(props: Partial<ComponentProps<typeof Dialog>>) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button onClick={() => setOpen(true)}>Open</button>
      {open && <Dialog title="Create a room" {...props} onClose={() => { close(); setOpen(false); }} />}
    </>
  );
}

function openPage(props: Partial<ComponentProps<typeof Dialog>> = {}) {
  render(<Page {...props} />);
  button('Open').focus();
  fireEvent.click(button('Open'));
}

describe('Dialog', () => {
  it('is named by its title and described by its subtitle', () => {
    openPage({ subtitle: 'Friends join with a link.', footer });
    const dialog = screen.getByRole('dialog', { name: 'Create a room' });
    expect(dialog).toHaveAccessibleDescription('Friends join with a link.');
  });

  it('fills the window when asked to, with more buttons beside the one that closes it', () => {
    openPage({ full: true, actions: <Button>Save it</Button>, children: 'A picture' });
    const header = screen.getByRole('heading', { name: 'Create a room' }).parentElement!;
    expect([...header.querySelectorAll('button')].map((item) => item.textContent || item.ariaLabel)).toEqual(['Save it', 'Close']);
    fireEvent.click(button('Close'));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(button('Open')).toHaveFocus();
  });

  it('starts at the first field, then at the primary button, then at any button', () => {
    openPage({ footer, children: name });
    expect(screen.getByLabelText('Name')).toHaveFocus();
    type('Escape');

    render(<Dialog title="Welcome" onClose={close} footer={footer} />);
    expect(button('Create')).toHaveFocus();

    render(<Dialog title="Delete it?" onClose={close} footer={<Button>Keep it</Button>} />);
    expect(button('Keep it')).toHaveFocus();
  });

  it('starts at the chosen option, not at the first one', () => {
    const options = [{ value: 'day', label: '1 day' }, { value: 'week', label: '1 week' }] as const;
    openPage({ footer, children: <Segmented label="Expires" value="week" options={options} onChange={() => {}} /> });
    expect(screen.getByRole('radio', { name: '1 week' })).toHaveFocus();
  });

  it('starts at its title when all it has is a close icon', () => {
    openPage({ children: <p>Version 1</p> });
    expect(button('Close')).not.toHaveFocus();
    expect(screen.getByRole('heading', { name: 'Create a room' })).toHaveFocus();
  });

  it('starts where it is told to', () => {
    function Invite() {
      const link = useRef<HTMLInputElement>(null);
      return (
        <Dialog title="Invite people" onClose={close} initialFocus={link}>
          <input aria-label="Search friends" />
          <input ref={link} aria-label="Link" />
        </Dialog>
      );
    }
    render(<Invite />);
    expect(screen.getByLabelText('Link')).toHaveFocus();
  });

  it('has a close icon only when it has no buttons', () => {
    openPage({ children: name });
    fireEvent.click(button('Close'));
    expect(close).toHaveBeenCalledOnce();
    render(<Dialog title="Create a room" onClose={close} footer={footer} />);
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();
  });

  it('gives focus back when it closes', () => {
    openPage({ footer, children: name });
    type('Escape');
    expect(close).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(button('Open')).toHaveFocus();
  });

  it('leaves closing to its owner', () => {
    render(<Dialog title="Create a room" onClose={close} footer={footer} />);
    type('Escape');
    expect(close).toHaveBeenCalledOnce();
    expect(screen.getByRole('dialog')).toBeVisible();
  });

  it('closes on a press outside, but not when selecting text ends there', () => {
    openPage({ footer, children: name });
    const dialog = screen.getByRole('dialog');
    fireEvent.pointerDown(screen.getByLabelText('Name'));
    fireEvent.click(dialog);
    press(screen.getByRole('heading', { name: 'Create a room' }));
    expect(close).not.toHaveBeenCalled();
    press(dialog);
    expect(close).toHaveBeenCalledOnce();
  });

  it('stays open when a press outside, or Esc, was for a menu in it', () => {
    openPage({
      children: (
        <Menu trigger={(props) => <Button {...props}>Quality</Button>}>
          <MenuItem onSelect={() => {}}>Sharp text</MenuItem>
        </Menu>
      ),
    });
    fireEvent.click(button('Quality'));
    press(screen.getByRole('dialog'));
    expect(screen.queryByRole('menu')).toBeNull();
    fireEvent.click(button('Quality'));
    type('Escape');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(button('Quality')).toHaveFocus();
    expect(close).not.toHaveBeenCalled();
  });

  it('presses the primary button with Enter in a field', () => {
    openPage({ footer, children: name });
    type('Enter');
    expect(create).toHaveBeenCalledOnce();
  });

  it('leaves Enter alone while an input method is composing, and in a longer text', () => {
    openPage({ footer, children: <>{name}<TextArea aria-label="Message" value="" onChange={() => {}} /></> });
    type('Enter', { isComposing: true });
    // Safari ends the composition before it reports the key.
    type('Enter', { keyCode: 229 });
    screen.getByLabelText('Message').focus();
    type('Enter');
    expect(create).not.toHaveBeenCalled();
  });

  it('does nothing with Enter while the primary button is disabled or busy', () => {
    const { rerender } = render(
      <Dialog title="Create a room" onClose={close} footer={<Button variant="primary" disabled onClick={create}>Create</Button>}>{name}</Dialog>,
    );
    type('Enter');
    rerender(
      <Dialog title="Create a room" onClose={close} footer={<Button variant="primary" busy onClick={create}>Create</Button>}>{name}</Dialog>,
    );
    type('Enter');
    expect(create).not.toHaveBeenCalled();
  });

  it('leaves Enter to a form', () => {
    const submit = vi.fn((event: FormEvent) => event.preventDefault());
    openPage({ footer, children: <form onSubmit={submit}>{name}</form> });
    // Not prevented, so the browser submits the form.
    expect(type('Enter')).toBe(true);
    expect(create).not.toHaveBeenCalled();
  });

  it('keeps its keys from the page behind it', () => {
    const shortcut = vi.fn();
    window.addEventListener('keydown', shortcut);
    openPage({ footer, children: name });
    type('m');
    type('k', { ctrlKey: true });
    window.removeEventListener('keydown', shortcut);
    expect(shortcut).not.toHaveBeenCalled();
  });

  describe('and the keys of the page behind it', () => {
    /** What a listener on `window` heard, such as "keydown v". */
    function listen(phase: 'capture' | 'bubble'): string[] {
      const heard: string[] = [];
      const listener = (event: KeyboardEvent) => { heard.push(`${event.type} ${event.key}`); };
      for (const type of ['keydown', 'keyup'] as const) {
        window.addEventListener(type, listener, phase === 'capture');
        onTestFinished(() => window.removeEventListener(type, listener, phase === 'capture'));
      }
      return heard;
    }
    const pressKey = (key: string) => {
      fireEvent.keyDown(document.activeElement!, { key });
      fireEvent.keyUp(document.activeElement!, { key });
    };
    /** As when the focused control is removed or disabled. */
    const loseFocus = () => {
      (document.activeElement as HTMLElement).blur();
      expect(document.body).toHaveFocus();
    };

    it('lets push to talk hear them on their way down, and no shortcut on their way up', () => {
      const talk = listen('capture');
      const shortcuts = listen('bubble');
      openPage({ footer, children: name });
      pressKey('v');
      loseFocus();
      pressKey('m');
      expect(talk).toEqual(['keydown v', 'keyup v', 'keydown m', 'keyup m']);
      expect(shortcuts).toEqual([]);
      type('Escape');
      pressKey('k');
      expect(shortcuts).toEqual(['keydown k', 'keyup k']);
    });

    it('still keeps them back after a second dialog on top has closed', () => {
      const shortcuts = listen('bubble');
      const question = <Dialog title="Discard it?" onClose={close} />;
      const { rerender } = render(<><Dialog title="Create a room" onClose={close} />{question}</>);
      rerender(<><Dialog title="Create a room" onClose={close} />{null}</>);
      loseFocus();
      pressKey('m');
      expect(shortcuts).toEqual([]);
    });
  });

  it('closes one at a time when a second one opens from it', () => {
    function Members() {
      const [asking, setAsking] = useState(false);
      return (
        <Dialog title="Members" onClose={close}>
          <Button onClick={() => setAsking(true)}>Remove Mara</Button>
          {asking && (
            <ConfirmDialog
              title="Remove Mara?" body="They can join again." confirm="Remove" danger
              onConfirm={() => {}} onCancel={() => setAsking(false)}
            />
          )}
        </Dialog>
      );
    }
    render(<Members />);
    button('Remove Mara').focus();
    fireEvent.click(button('Remove Mara'));
    expect(button('Cancel')).toHaveFocus();
    type('Escape');
    expect(screen.queryByRole('dialog', { name: 'Remove Mara?' })).toBeNull();
    expect(button('Remove Mara')).toHaveFocus();
    expect(close).not.toHaveBeenCalled();
    type('Escape');
    expect(close).toHaveBeenCalledOnce();
  });
});

describe('ConfirmDialog', () => {
  const remove = vi.fn();
  const cancel = vi.fn();
  const confirm = (props: Partial<ComponentProps<typeof ConfirmDialog>> = {}) => (
    <ConfirmDialog
      title="Remove Mara from Weekend crew?"
      body="They lose access to every channel."
      confirm="Remove Mara"
      onConfirm={remove}
      onCancel={cancel}
      {...props}
    />
  );

  it('asks, says what will happen, and offers both ways out', () => {
    render(confirm());
    expect(screen.getByRole('dialog', { name: 'Remove Mara from Weekend crew?' }))
      .toHaveAccessibleDescription('They lose access to every channel.');
    fireEvent.click(button('Remove Mara'));
    fireEvent.click(button('Cancel'));
    expect(remove).toHaveBeenCalledOnce();
    expect(cancel).toHaveBeenCalledOnce();
  });

  it('starts at the action, or at Cancel when it destroys something', () => {
    render(confirm({ confirm: 'Leave and open room', cancel: 'Stay in call' }));
    expect(button('Leave and open room')).toHaveFocus();
    render(confirm({ danger: true }));
    expect(button('Cancel')).toHaveFocus();
  });

  it('cannot be left or repeated while the action runs', () => {
    render(confirm({ danger: true, busy: true }));
    type('Escape');
    press(screen.getByRole('dialog'));
    fireEvent.click(button('Cancel'));
    fireEvent.click(button('Remove Mara'));
    expect(button('Cancel')).toBeDisabled();
    expect(button('Remove Mara')).toHaveAttribute('aria-busy', 'true');
    expect(cancel).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
  });

  it('says why it failed, and can be tried again', () => {
    render(confirm({ error: 'Can’t reach the server. Try again.' }));
    expect(screen.getByRole('alert')).toHaveTextContent('Can’t reach the server. Try again.');
    fireEvent.click(button('Remove Mara'));
    expect(remove).toHaveBeenCalledOnce();
  });
});
