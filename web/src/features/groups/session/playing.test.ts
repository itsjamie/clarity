import { Playing } from './playing';

it('stops what plays when something else begins, and never what already ended', () => {
  const playing = new Playing();
  const [first, second, third] = [vi.fn(), vi.fn(), vi.fn()];
  const ended = playing.begin(first);
  playing.begin(first);
  expect(first).not.toHaveBeenCalled();
  const over = playing.begin(second);
  expect(first).toHaveBeenCalledOnce();
  // It is not the turn of the first one anymore.
  ended();
  over();
  playing.begin(third);
  expect(second).not.toHaveBeenCalled();
});
