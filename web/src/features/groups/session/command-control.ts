import { canRetry, commandTransition, type CommandState, type Outcome } from './command-outcome';
import { explain } from './errors';
import type { LocalCommand } from './groups-machine';

interface Sender {
  send: (command: LocalCommand) => Promise<Outcome>;
  /** Hears how a command ended whose control is gone. */
  report: (command: LocalCommand, outcome: Outcome) => void;
}

/** What a control shows about the command it gave. */
export interface CommandView {
  busy: boolean;
  /** Why the last one did not work, in words. */
  failure?: string;
  /** Tries the same command again. Missing when that cannot help. */
  retry?: () => void;
}

/** Runs the commands of one control and keeps how the last one went. If the
 * control is gone by then, the app hears of it instead. */
export class CommandControl {
  #state: CommandState = { kind: 'idle' };
  #view: CommandView = { busy: false };
  readonly #listeners = new Set<() => void>();

  constructor(private readonly sender: Sender) {}

  getSnapshot = () => this.#view;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  /** Resolves to whether it worked, so that the control goes on from there. For
   * a control that is gone it is false, because its user is elsewhere by then.
   * A second run waits for nobody and does nothing while the first is on its
   * way. */
  run = async (command: LocalCommand): Promise<boolean> => {
    if (this.#state.kind === 'running') return false;
    const ticket = Symbol();
    this.#apply({ kind: 'run', ticket, command });
    const outcome = await this.sender.send(command);
    const gone = this.#listeners.size === 0;
    if (gone) this.sender.report(command, outcome);
    this.#apply({ kind: 'settle', ticket, outcome });
    return outcome.kind === 'done' && !gone;
  };

  clear = () => this.#apply({ kind: 'clear' });

  #apply(event: Parameters<typeof commandTransition>[1]) {
    const next = commandTransition(this.#state, event);
    if (next === this.#state) return;
    this.#state = next;
    this.#view = next.kind !== 'failed' ? { busy: next.kind === 'running' } : {
      busy: false, failure: explain(next.command, next.outcome),
      ...(canRetry(next.outcome) && { retry: () => { void this.run(next.command); } }),
    };
    this.#listeners.forEach(listener => listener());
  }
}
