import { renderHook } from '@testing-library/react';
import { GroupsContext, useSend } from './groups-context';
import type { GroupsSession } from './groups-session';

it('leaves an answer to the session once nobody is there to hear it', async () => {
  const command = { type: 'issueDeviceLink' } as const;
  const done = { kind: 'done' } as const;
  const session = { send: vi.fn().mockResolvedValue(done), report: vi.fn() };
  const { result, unmount } = renderHook(useSend, {
    wrapper: ({ children }) => <GroupsContext value={session as unknown as GroupsSession}>{children}</GroupsContext>,
  });
  await expect(result.current(command)).resolves.toBe(done);
  expect(session.report).not.toHaveBeenCalled();
  const late = result.current(command);
  unmount();
  await expect(late).resolves.toBeUndefined();
  expect(session.report).toHaveBeenCalledExactlyOnceWith(command, done);
});
