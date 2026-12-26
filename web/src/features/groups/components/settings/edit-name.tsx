import { useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { TextInput } from '@/components/ui/field';
import { SettingsRow } from '@/components/ui/settings-group';
import { isComposing } from '@/utils/composition';
import { useCommand } from '../../session/groups-context';
import type { LocalCommand } from '../../session/groups-machine';
import { CommandError } from '../command-error';

/** A row whose name is edited in place. Enter or Save keeps it, Esc does not. */
export function EditName({ label, name, leading, command }: { label: string; name: string; leading?: ReactNode; command: (name: string) => LocalCommand }) {
  const { busy, failure, retry, run, clear } = useCommand();
  const [text, setText] = useState<string>();
  const next = text?.trim();
  const changed = !!next && next !== name;
  const stop = () => {
    setText(undefined);
    clear();
  };
  const save = async () => {
    if (!changed) return stop();
    if (await run(command(next))) setText(undefined);
  };
  return <>
    <SettingsRow title={label} leading={leading}>
      {control => <span className="edit-name">
        <TextInput {...control} value={text ?? name} maxLength={48} autoComplete="off" spellCheck={false} onChange={event => {
          setText(event.target.value);
          clear();
        }} onKeyDown={event => {
          if (isComposing(event.nativeEvent)) return;
          if (event.key === 'Enter') void save();
          else if (event.key === 'Escape' && text !== undefined) {
            event.stopPropagation();
            stop();
          }
        }} />
        {changed && <Button variant="primary" busy={busy} onClick={() => void save()}>Save</Button>}
      </span>}
    </SettingsRow>
    <CommandError failure={failure} retry={retry} />
  </>;
}
