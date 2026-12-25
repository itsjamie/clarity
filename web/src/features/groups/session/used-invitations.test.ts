import { webcrypto } from 'node:crypto';
import { recallInvitation, rememberInvitation } from './used-invitations';

const code = '0123456789abcdef0123456789abcdef';
const other = (number: number) => number.toString(16).padStart(32, '0');

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal('crypto', webcrypto);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('knows where a used code led, without keeping the code', async () => {
  await expect(recallInvitation(code)).resolves.toBeUndefined();
  await rememberInvitation(code, 'crew');
  await expect(recallInvitation(code)).resolves.toBe('crew');
  await expect(recallInvitation(other(1))).resolves.toBeUndefined();
  expect(localStorage).toHaveLength(1);
  expect(JSON.stringify({ ...localStorage })).not.toContain(code);
});

it('keeps the last twenty, each of them once', async () => {
  for (let number = 0; number < 21; number++) await rememberInvitation(other(number), 'group ' + number);
  await expect(recallInvitation(other(0))).resolves.toBeUndefined();
  await expect(recallInvitation(other(1))).resolves.toBe('group 1');
  await rememberInvitation(other(1), 'another group');
  await rememberInvitation(code, 'crew');
  await expect(recallInvitation(other(1))).resolves.toBe('another group');
  await expect(recallInvitation(other(2))).resolves.toBeUndefined();
  await expect(recallInvitation(other(3))).resolves.toBe('group 3');
});

it('goes on without its list when that cannot be read or written', async () => {
  localStorage.setItem('clarity:groups:used-invitations', 'not a list');
  await expect(recallInvitation(code)).resolves.toBeUndefined();
  localStorage.setItem('clarity:groups:used-invitations', '[null, 1, {"digest": 2}, {"groupId": "crew"}]');
  await expect(recallInvitation(code)).resolves.toBeUndefined();
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new DOMException('Full', 'QuotaExceededError'); });
  await expect(rememberInvitation(code, 'crew')).resolves.toBeUndefined();
  await expect(recallInvitation(code)).resolves.toBeUndefined();
});
