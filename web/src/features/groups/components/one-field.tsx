import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Button, IconButton, type ButtonVariant } from '@/components/ui/button';
import { Field, TextInput } from '@/components/ui/field';
import { Icon, type IconName } from '@/components/ui/icon';

interface OneFieldProps {
  label: string;
  /** The label stands in the field, below words that say what it is for. With
   * an icon it is a row of a list. */
  bare?: boolean | IconName;
  hint?: ReactNode;
  /** What is wrong with the text, or why the action failed. */
  error?: ReactNode;
  value: string;
  onChange: (value: string) => void;
  /** What the button says. */
  action: string;
  variant?: ButtonVariant;
  /** Runs with the trimmed text, which is never empty. */
  onSubmit: (value: string) => void;
  busy?: boolean;
  disabled?: boolean;
  /** For a code that gives away an account: hidden, and nothing remembers it. */
  secret?: boolean;
  /** For codes and keys. A phone's keyboard changes nothing in it. */
  mono?: boolean;
  maxLength?: number;
  placeholder?: string;
  inputRef?: React.Ref<HTMLInputElement>;
}

/** One field with one button beside it. The parent keeps the text, and empties
 * it once it was used. The keyboard is then back in the field, because an empty
 * one has no button to press. */
export function OneField({ label, bare = false, hint, error, value, onChange, action, variant = 'neutral', onSubmit, busy, disabled, secret, mono,
  maxLength, placeholder = bare ? label : undefined, inputRef }: OneFieldProps) {
  const [shown, show] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const filled = useRef(false);
  useEffect(() => {
    const at = document.activeElement;
    if (filled.current && !value && (at === document.body || form.current?.contains(at))) form.current?.querySelector('input')?.focus();
    filled.current = !!value;
  }, [value]);
  const size = bare ? 'md' : 'lg';
  const icon = typeof bare === 'string' && bare;
  return (
    <form ref={form} className={icon ? 'one-field one-field--row' : 'one-field'} onSubmit={event => {
      event.preventDefault();
      if (value.trim() && !busy) onSubmit(value.trim());
    }}>
      {icon && <Icon name={icon} size={18} />}
      <Field label={label} bare={!!bare} hint={hint} error={error}>
        {control => <span className="one-field__row">
          <TextInput {...control} ref={inputRef} size={size} type={secret && !shown ? 'password' : 'text'} mono={mono} value={value} maxLength={maxLength}
            placeholder={placeholder} autoComplete="off" autoCapitalize={mono ? 'none' : undefined} autoCorrect={mono ? 'off' : undefined}
            spellCheck={false} onChange={event => onChange(event.target.value)}
            trailing={secret && <IconButton icon={shown ? 'eye-off' : 'eye'} size="sm" label={shown ? 'Hide what you type' : 'Show what you type'} onClick={() => show(!shown)} />} />
          <Button type="submit" size={size} variant={variant} busy={busy} disabled={disabled || !value.trim()}>{action}</Button>
        </span>}
      </Field>
    </form>
  );
}
