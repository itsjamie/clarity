import { fireEvent, render, screen } from '@testing-library/react';
import { Dialog } from '@/components/ui/dialog';
import { useTalkKey } from './use-talk-key';

const engine = { keyDown: vi.fn(), keyUp: vi.fn() };
function Page({ enabled = true, asking = false, recording }: { enabled?: boolean; asking?: boolean; recording?: boolean }) {
  useTalkKey(engine, enabled);
  return <>
    <h1 tabIndex={-1}>Lounge</h1>
    <button type="button" data-hold-to-talk>Hold to talk</button>
    <button type="button">Mute</button>
    <textarea aria-label="Message" />
    <div data-recording={recording} />
    <div role="menu"><button type="button" role="menuitem">Video</button></div>
    {asking && <Dialog title="Audio settings" onClose={() => undefined}>
      <label><input type="checkbox" />Push to talk</label>
      <input aria-label="Name" />
    </Dialog>}
  </>;
}
beforeEach(() => vi.clearAllMocks());
const talk = (target: Element) => {
  fireEvent.keyDown(target, { code: 'KeyV', key: 'v' });
  const started = engine.keyDown.mock.calls.length === 1;
  fireEvent.keyUp(target, { code: 'KeyV', key: 'v' });
  return started && engine.keyUp.mock.calls.length === 1;
};

it('talks while V is held, on any page', () => {
  render(<Page />);
  expect(talk(screen.getByRole('heading', { name: 'Lounge' }))).toBe(true);
});

// W16
it('talks while a dialog is open, which keeps its key events to itself', () => {
  render(<Page asking />);
  expect(talk(screen.getByRole('heading', { name: 'Audio settings' }))).toBe(true);
  vi.clearAllMocks();
  expect(talk(screen.getByRole('checkbox', { name: 'Push to talk' }))).toBe(true);
});

it('leaves a letter to a field or a menu', () => {
  render(<Page asking />);
  for (const target of [screen.getByRole('textbox', { name: 'Name' }), screen.getByLabelText('Message'), screen.getByText('Video')]) {
    fireEvent.keyDown(target, { code: 'KeyV', key: 'v' });
  }
  expect(engine.keyDown).not.toHaveBeenCalled();
});

it('keeps a voice message in the making from the call', () => {
  const { rerender } = render(<Page recording />);
  expect(talk(document.body)).toBe(false);
  rerender(<Page />);
  vi.clearAllMocks();
  expect(talk(document.body)).toBe(true);
});

it('stops when a field takes the focus, and always hears the release', () => {
  render(<Page />);
  fireEvent.keyDown(document.body, { code: 'KeyV', key: 'v' });
  fireEvent.focusIn(screen.getByLabelText('Message'));
  expect(engine.keyUp).toHaveBeenCalledOnce();
  fireEvent.keyUp(screen.getByLabelText('Message'), { code: 'KeyV', key: 'v' });
  expect(engine.keyUp).toHaveBeenCalledTimes(2);
});

it('ignores held repeats, shortcuts and input methods', () => {
  render(<Page />);
  for (const more of [{ repeat: true }, { ctrlKey: true }, { altKey: true }, { metaKey: true }, { shiftKey: true }, { keyCode: 229 }]) {
    fireEvent.keyDown(document.body, { code: 'KeyV', key: 'v', ...more });
  }
  expect(engine.keyDown).not.toHaveBeenCalled();
});

it('holds the talk button with Space or Enter, and no other button', () => {
  render(<Page />);
  for (const key of [' ', 'Enter']) {
    fireEvent.keyDown(screen.getByRole('button', { name: 'Hold to talk' }), { key });
    fireEvent.keyUp(screen.getByRole('button', { name: 'Hold to talk' }), { key });
    fireEvent.keyDown(screen.getByRole('button', { name: 'Mute' }), { key });
  }
  expect(engine.keyDown).toHaveBeenCalledTimes(2);
  expect(engine.keyUp).toHaveBeenCalledTimes(2);
});

it('lets go when push to talk is turned off', () => {
  const { rerender } = render(<Page />);
  fireEvent.keyDown(document.body, { code: 'KeyV', key: 'v' });
  rerender(<Page enabled={false} />);
  expect(engine.keyUp).toHaveBeenCalledOnce();
  fireEvent.keyDown(document.body, { code: 'KeyV', key: 'v' });
  expect(engine.keyDown).toHaveBeenCalledOnce();
});
