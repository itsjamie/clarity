import { useLayoutEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { TextInput } from '@/components/ui/field';
import { Icon, type IconName } from '@/components/ui/icon';
import { isComposing } from '@/utils/composition';
import { useCommand } from '../../session/groups-context';
import type { LocalCommand } from '../../session/groups-machine';
import { CommandError } from '../command-error';

interface NameRowProps {
  icon: IconName;
  label: string;
  /** What the button says. Enter does the same. */
  action: string;
  command: (name: string) => LocalCommand;
  /** The name to change, for a row that takes the place of another one. */
  name?: string;
  /** The name was changed, or is to stay as it is. Without this, the row empties
   * and waits for the next name. */
  onClose?: () => void;
}

/** A row of a list with a name to type. */
export function NameRow({ icon, label, action, command, name = '', onClose }: NameRowProps) {
  const { busy, failure, retry, run, clear } = useCommand();
  const [text, setText] = useState(name);
  const field = useRef<HTMLInputElement>(null);
  const row = useRef<HTMLDivElement>(null);
  const next = text.trim();
  // It ends a list that may reach the edge of the window, and the reason comes below it.
  useLayoutEffect(() => { if (failure) row.current?.nextElementSibling?.scrollIntoView?.({ block: 'nearest' }); }, [failure]);
  const stop = () => {
    setText('');
    clear();
    onClose?.();
  };
  const save = async () => {
    if (!next || (next !== name && !await run(command(next)))) return;
    stop();
    field.current?.focus();
  };
  return <>
    <div ref={row} className="name-row">
      <Icon name={icon} size={18} />
      <TextInput ref={field} autoFocus={!!onClose} size="md" aria-label={label} placeholder={onClose ? undefined : label} value={text} maxLength={48}
        autoComplete="off" spellCheck={false} onFocus={event => { if (onClose) event.target.select(); }} onChange={event => {
          setText(event.target.value);
          clear();
        }} onKeyDown={event => {
          if (isComposing(event.nativeEvent)) return;
          if (event.key === 'Enter') void save();
          else if (event.key === 'Escape' && (onClose || text)) {
            event.stopPropagation();
            stop();
          }
        }} />
      {onClose && <Button onClick={stop} disabled={busy}>Cancel</Button>}
      <Button variant={onClose ? 'primary' : 'neutral'} busy={busy} disabled={!next} onClick={() => void save()}>{action}</Button>
    </div>
    <CommandError failure={failure} retry={retry && (() => void save())} />
  </>;
}
