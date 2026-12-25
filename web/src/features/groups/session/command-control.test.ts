import { CommandControl } from './command-control';
import type { Outcome } from './command-outcome';
import type { LocalCommand } from './groups-machine';

const rename = { type: 'rename', groupId: 'g', name: 'New' } as const;

function sender() {
  const sent: LocalCommand[] = [];
  const settle: ((outcome: Outcome) => void)[] = [];
  const report = vi.fn();
  const send = (command: LocalCommand) => {
    sent.push(command);
    return new Promise<Outcome>(resolve => settle.push(resolve));
  };
  return { sent, settle, report, control: new CommandControl({ send, report }) };
}

it('sends a double click once and is busy until the reply', async () => {
  const { sent, settle, control } = sender();
  const shown = vi.fn();
  control.subscribe(shown);
  const first = control.run(rename);
  await expect(control.run(rename)).resolves.toBe(false);
  expect(sent).toEqual([rename]);
  expect(control.getSnapshot()).toEqual({ busy: true });
  settle[0]!({ kind: 'done' });
  await expect(first).resolves.toBe(true);
  expect(control.getSnapshot()).toEqual({ busy: false });
  expect(shown).toHaveBeenCalledTimes(2);
});

it('explains a failure where it happened and retries only what can still work', async () => {
  const { sent, settle, control, report } = sender();
  control.subscribe(() => undefined);
  const busy = control.run(rename);
  settle[0]!({ kind: 'refused', error: 'unavailable' });
  await expect(busy).resolves.toBe(false);
  expect(control.getSnapshot().failure).toMatch(/busy/);
  control.getSnapshot().retry!();
  expect(sent).toEqual([rename, rename]);
  expect(control.getSnapshot()).toEqual({ busy: true });
  settle[1]!({ kind: 'refused', error: 'forbidden' });
  await vi.waitFor(() => expect(control.getSnapshot().failure).toMatch(/permission/));
  expect(control.getSnapshot()).not.toHaveProperty('retry');
  control.clear();
  expect(control.getSnapshot()).toEqual({ busy: false });
  expect(report).not.toHaveBeenCalled();
});

it('reports a failure to the app when the control is gone', async () => {
  const { settle, control, report } = sender();
  const leave = control.subscribe(() => undefined);
  const run = control.run(rename);
  leave();
  settle[0]!({ kind: 'unconfirmed' });
  await run;
  expect(report).toHaveBeenCalledWith(rename, { kind: 'unconfirmed' });
});

it('lets nothing follow a success when the control is gone', async () => {
  const { settle, control, report } = sender();
  const leave = control.subscribe(() => undefined);
  const run = control.run(rename);
  leave();
  settle[0]!({ kind: 'done' });
  await expect(run).resolves.toBe(false);
  expect(report).toHaveBeenCalledWith(rename, { kind: 'done' });
});
