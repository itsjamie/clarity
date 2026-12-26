import { useId } from 'react';

import { cx } from './cx';
import { Icon, type IconName } from './icon';

interface SegmentedProps<T extends string> {
  /** Names the choice for screen readers. */
  label: string;
  value: T;
  /** Two to four. Use a `Select` for more. */
  options: readonly { value: T; label: string; icon?: IconName; disabled?: boolean }[];
  onChange: (value: T) => void;
  disabled?: boolean;
  /** Fills the width it is given, with equal parts. */
  full?: boolean;
}

/** One of a few options, all in view. Arrow keys move between them. */
export function Segmented<T extends string>({
  label, value, options, onChange, disabled = false, full = false,
}: SegmentedProps<T>) {
  const name = useId();
  return (
    <div role="radiogroup" aria-label={label} className={cx('ui-segmented', full && 'ui-segmented--full')}>
      {options.map((option) => (
        <label key={option.value} className="ui-segmented__option">
          <input
            type="radio"
            name={name}
            value={option.value}
            checked={option.value === value}
            disabled={disabled || option.disabled}
            onChange={() => onChange(option.value)}
          />
          {option.icon && <Icon name={option.icon} size={16} />}
          <span>{option.label}</span>
        </label>
      ))}
    </div>
  );
}
