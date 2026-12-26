import { fireEvent, render, screen } from '@testing-library/react';
import { Dialog } from '@/components/ui/dialog';
import { useGlobalHotkeys } from './use-global-hotkeys';

const handlers = { onTogglePalette: vi.fn(), onCreateRoom: vi.fn(), onAddFriend: vi.fn(), onOpenSettings: vi.fn() };
function App({ asking = false }: { asking?: boolean }) {
  useGlobalHotkeys(handlers);
  return <>
    <textarea aria-label="Message" />
    {asking && <Dialog title="Delete this message?" onClose={() => undefined} />}
  </>;
}
beforeEach(() => vi.clearAllMocks());

it('works while the message box has focus', () => {
  render(<App />);
  const box = screen.getByRole('textbox');
  fireEvent.keyDown(box, { key: 'k', ctrlKey: true });
  fireEvent.keyDown(box, { key: 'n', metaKey: true });
  fireEvent.keyDown(box, { key: 'A', ctrlKey: true, shiftKey: true });
  fireEvent.keyDown(box, { key: ',', ctrlKey: true });
  for (const handler of Object.values(handlers)) expect(handler).toHaveBeenCalledOnce();
});

it('leaves typing alone, also with AltGr', () => {
  render(<App />);
  const box = screen.getByRole('textbox');
  for (const keys of [{ key: 'k' }, { key: ',', ctrlKey: true, altKey: true }, { key: 'k', ctrlKey: true, shiftKey: true }, { key: 'a', ctrlKey: true }]) {
    expect(fireEvent.keyDown(box, keys)).toBe(true);
  }
  for (const handler of Object.values(handlers)) expect(handler).not.toHaveBeenCalled();
});

it('opens nothing on top of a dialog', () => {
  render(<App asking />);
  fireEvent.keyDown(screen.getByRole('heading', { name: 'Delete this message?' }), { key: 'k', ctrlKey: true });
  expect(handlers.onTogglePalette).not.toHaveBeenCalled();
});
