import { useId, type ReactNode } from 'react';

import { Spinner } from './spinner';

interface SwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  /** One line about what it does, or why it cannot change. */
  description?: ReactNode;
  disabled?: boolean;
  /** The change is on its way. Presses do nothing until it ends. */
  busy?: boolean;
}

/** Turns one thing on or off at once. The whole line is the target. In a `SettingsGroup` it is a row. */
export function Switch({ checked, onChange, label, description, disabled = false, busy = false }: SwitchProps) {
  const id = useId();
  return (
    <label className="ui-switch" data-disabled={disabled || undefined}>
      <span className="ui-row-text">
        <span id={`${id}-label`} className="ui-row-text__title">{label}</span>
        {description && <span id={`${id}-description`} className="ui-row-text__description">{description}</span>}
      </span>
      {busy && <Spinner />}
      <input
        type="checkbox"
        role="switch"
        className="ui-switch__track"
        aria-labelledby={`${id}-label`}
        aria-describedby={description ? `${id}-description` : undefined}
        aria-busy={busy || undefined}
        aria-disabled={busy || undefined}
        checked={checked}
        disabled={disabled}
        onChange={(event) => { if (!busy) onChange(event.currentTarget.checked); }}
      />
    </label>
  );
}
