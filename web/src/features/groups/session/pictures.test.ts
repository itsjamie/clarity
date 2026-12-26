import { TransferError } from './file-transfer';
import { Pictures } from './pictures';

const at = { groupId: 'g', channelId: 't' };
const wait = async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); };

/** A gallery whose transfers end when the test says so. */
function open() {
  const transfers: { id: string; signal: AbortSignal; end: (error?: Error) => Promise<void> }[] = [];
  const images: { width: number; height: number; close: ReturnType<typeof vi.fn> }[] = [];
  const state = { free: true };
  vi.stubGlobal('createImageBitmap', () => {
    const image = { width: 300, height: 200, close: vi.fn() };
    images.push(image);
    return Promise.resolve(image);
  });
  const pictures = new Pictures({
    free: () => state.free,
    fetch: (_, id, signal) => new Promise((resolve, reject) => transfers.push({ id, signal, end: error => {
      if (error) reject(error);
      else resolve(new Blob());
      return wait();
    } })),
  });
  const heard = vi.fn();
  pictures.subscribe(heard);
  return { pictures, transfers, images, state, heard };
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('shows one picture after the other and remembers how large they were', async () => {
  const { pictures, transfers, images, heard } = open();
  pictures.near(at, 'a');
  pictures.near(at, 'b');
  expect(transfers.map(({ id }) => id)).toEqual(['a']);
  await transfers[0]!.end();
  expect(pictures.get('a')).toEqual({ kind: 'shown', image: images[0] });
  expect(pictures.sizeOf('a')).toEqual({ width: 300, height: 200 });
  expect(transfers.map(({ id }) => id)).toEqual(['a', 'b']);
  expect(heard).toHaveBeenCalled();
});

it('stops the transfer and frees the memory of messages that are gone', async () => {
  const { pictures, transfers, images } = open();
  pictures.near(at, 'a');
  await transfers[0]!.end();
  pictures.near(at, 'b');
  pictures.near(at, 'c');
  pictures.keep(new Set(['c']));
  expect(images[0]!.close).toHaveBeenCalled();
  expect(pictures.sizeOf('a')).toBeUndefined();
  expect(transfers[1]!.signal.aborted).toBe(true);
  expect(pictures.get('c')?.kind).toBe('loading');
  // It arrives anyway, and nobody wants it.
  await transfers[1]!.end();
  expect(pictures.get('b')).toBeUndefined();
  expect(images.at(-1)!.close).toHaveBeenCalled();
});

it('waits for files that people move, but not when someone asks for the picture', async () => {
  const { pictures, transfers, state } = open();
  state.free = false;
  pictures.near(at, 'a');
  expect(transfers).toHaveLength(0);
  pictures.ask(at, 'b');
  expect(transfers.map(({ id }) => id)).toEqual(['b']);
  await transfers[0]!.end();
  expect(transfers).toHaveLength(1);
  state.free = true;
  pictures.resume();
  expect(transfers.map(({ id }) => id)).toEqual(['b', 'a']);
});

it('tries again after a rest when the server is busy', async () => {
  vi.useFakeTimers();
  const { pictures, transfers } = open();
  pictures.near(at, 'a');
  await transfers[0]!.end(new TransferError('limitReached'));
  expect(transfers).toHaveLength(1);
  vi.advanceTimersByTime(5_000);
  expect(transfers).toHaveLength(2);
  // A file that is no picture stays one.
  await transfers[1]!.end(new Error('The source image could not be decoded.'));
  expect(pictures.get('a')).toEqual({ kind: 'failed', asked: false, error: 'invalid' });
});

it('loads nothing by itself for someone who saves data', () => {
  vi.stubGlobal('navigator', { connection: { saveData: true } });
  const { pictures, transfers } = open();
  expect(pictures.automatic).toBe(false);
  pictures.near(at, 'a');
  expect(transfers).toHaveLength(0);
  pictures.ask(at, 'a');
  expect(transfers).toHaveLength(1);
});
