import { useId, type ComponentPropsWithRef, type CSSProperties, type ReactNode } from 'react';

import { IconButton } from './button';
import { cx } from './cx';
import { Icon, type IconName } from './icon';

/** Spread onto the control of a `Field`. */
export interface FieldControl {
  id: string;
  'aria-describedby': string | undefined;
  'aria-invalid': true | undefined;
}

interface FieldProps {
  label: string;
  /** Only screen readers get the label. For a control that shows the same words itself. */
  bare?: boolean;
  /** One short sentence under the control. */
  hint?: ReactNode;
  /** What is wrong and what to do. Takes the place of the hint, and is read out. */
  error?: ReactNode;
  children: (control: FieldControl) => ReactNode;
}

/** A label, its control, and one line of help or an error. */
export function Field({ label, bare, hint, error, children }: FieldProps) {
  const id = useId();
  const message = error || hint;
  return (
    <div className="ui-field">
      <label htmlFor={id} className={bare ? 'sr-only' : undefined}>{label}</label>
      {children({
        id,
        'aria-describedby': message ? `${id}-message` : undefined,
        'aria-invalid': error ? true : undefined,
      })}
      {message && (
        <p
          // A new element for an error. Screen readers may miss a role that changes in place.
          key={error ? 'error' : 'hint'}
          id={`${id}-message`}
          role={error ? 'alert' : undefined}
          className="ui-field__message"
        >
          {error && <Icon name="warning" size={14} />}
          <span>{message}</span>
        </p>
      )}
    </div>
  );
}

/** 40 tall in a form, 32 in a bar. Inside a `SettingsRow` it is 32 without being told. */
type ControlSize = 'md' | 'lg';

interface TextInputProps extends Omit<ComponentPropsWithRef<'input'>, 'size'> {
  size?: ControlSize;
  leading?: IconName;
  /** A small icon button or a word inside the end of the field. */
  trailing?: ReactNode;
  /** For codes and links. */
  mono?: boolean;
}

export function TextInput({ size, leading, trailing, mono, className, ...props }: TextInputProps) {
  return (
    <span className={cx('ui-control', size && `ui-control--${size}`, mono && 'ui-control--mono', className)}>
      {leading && <Icon name={leading} size={16} />}
      <input type="text" {...props} />
      {trailing}
    </span>
  );
}

interface SelectProps extends Omit<ComponentPropsWithRef<'select'>, 'size' | 'multiple'> {
  size?: ControlSize;
}

/** The system's own picker, for one of many. Use `Segmented` when two to four should be in view. */
export function Select({ size, className, ...props }: SelectProps) {
  return (
    <span className={cx('ui-control ui-control--select', size && `ui-control--${size}`, className)}>
      <select {...props} />
      <Icon name="chevron-down" size={16} />
    </span>
  );
}

interface TextAreaProps extends ComponentPropsWithRef<'textarea'> {
  value: string;
  /** Starts at `rows` and grows with the text. */
  autoGrow?: boolean;
  /** Scrolls beyond this many lines. */
  maxRows?: number;
  /** No box of its own, for a field that holds more than text, such as the message composer. */
  bare?: boolean;
}

export function TextArea({
  value, autoGrow = false, maxRows = 8, rows = autoGrow ? 1 : 3, bare = false, className, ...props
}: TextAreaProps) {
  return (
    <span
      className={cx(
        'ui-text-area', !bare && 'ui-control ui-control--area', autoGrow && 'ui-text-area--grow', className,
      )}
      style={{ '--ui-max-rows': maxRows } as CSSProperties}
      // Drawn invisibly behind the text. It sets the height, without measuring and without a jump.
      data-text={autoGrow ? value : undefined}
    >
      <textarea {...props} value={value} rows={rows} />
    </span>
  );
}

interface SearchInputProps extends Omit<TextInputProps, 'type' | 'value' | 'onChange' | 'leading' | 'trailing'> {
  /** The accessible name, such as "Search messages". */
  label: string;
  value: string;
  onChange: (value: string) => void;
  /** Puts away a search that is not always there. Its button then does that at once. */
  onClose?: () => void;
}

/** A search field with a button that empties it. Esc is left to whatever the search belongs to. */
export function SearchInput({ label, value, onChange, onClose, ...props }: SearchInputProps) {
  return (
    <TextInput
      size="md"
      autoComplete="off"
      spellCheck={false}
      enterKeyHint="search"
      {...props}
      // Not type="search", whose own clear button and Esc differ between browsers.
      role="searchbox"
      aria-label={label}
      leading="search"
      value={value}
      onChange={(event) => onChange(event.currentTarget.value)}
      trailing={onClose ? <IconButton icon="close" size="sm" label="Close search" onClick={onClose} /> : value !== '' && (
        <IconButton
          icon="close"
          size="sm"
          label="Clear search"
          onClick={(event) => {
            const input = event.currentTarget.closest('.ui-control')!.querySelector('input')!;
            onChange('');
            input.focus();
          }}
        />
      )}
    />
  );
}
