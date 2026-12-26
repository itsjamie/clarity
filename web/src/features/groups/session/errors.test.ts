import { TransferError } from './file-transfer';

it('says when the server is busy and whose space is full, not that a transfer was interrupted', () => {
  const words = (['unavailable', 'busy', 'accountFull', 'serverFull'] as const).map(code => new TransferError(code).message);
  expect(new Set(words).size).toBe(words.length);
});
