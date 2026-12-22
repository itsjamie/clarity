import { checkPrimaryKey } from './primary-key';

it('resolves only a canonical 32-byte key', async () => {
  const toCode = vi.fn(() => Promise.resolve('clr-AAAA-BBBB'));
  const key = btoa(String.fromCharCode(...new Uint8Array(32).fill(7)));
  await expect(checkPrimaryKey(key, toCode)).resolves.toEqual({ kind: 'resolved', code: 'clr-AAAA-BBBB' });
  expect(toCode).toHaveBeenCalledWith(new Uint8Array(32).fill(7));
  toCode.mockClear();
  for (const bad of ['', '!', btoa('short'), key.replace('=', '')]) {
    await expect(checkPrimaryKey(bad, toCode)).resolves.toEqual({ kind: 'invalid' });
  }
  expect(toCode).not.toHaveBeenCalled();
  await expect(checkPrimaryKey(key, () => Promise.reject(new Error('no digest')))).resolves.toEqual({ kind: 'invalid' });
});
