import { useId, type ReactNode } from 'react';

interface SettingsGroupProps {
  title?: string;
  /** One line under the title. */
  description?: ReactNode;
  /** `SettingsRow` and `Switch`. */
  children: ReactNode;
}

/** An inset card of settings that belong together, separated by hairlines. */
export function SettingsGroup({ title, description, children }: SettingsGroupProps) {
  const id = useId();
  return (
    <div
      role="group"
      className="ui-settings"
      aria-labelledby={title ? `${id}-title` : undefined}
      aria-describedby={description ? `${id}-description` : undefined}
    >
      {title && <h2 id={`${id}-title`} className="ui-settings__title">{title}</h2>}
      {description && <p id={`${id}-description`} className="ui-settings__description">{description}</p>}
      <div className="ui-settings__card">{children}</div>
    </div>
  );
}

/** Spread onto a control that has no words of its own, such as a `Select`. */
export interface RowControl {
  'aria-labelledby': string;
  'aria-describedby': string | undefined;
}

interface SettingsRowProps {
  title: ReactNode;
  /** One line. */
  description?: ReactNode;
  /** The one trailing control, or a function of the attributes that name it after this row. */
  children?: ReactNode | ((control: RowControl) => ReactNode);
  /** Under the row and as wide as it: what it measures, or why it failed. */
  below?: ReactNode;
  /** An `Icon` or an `Avatar` before the title. */
  leading?: ReactNode;
}

/** One setting: what it is on the left, the control for it on the right. */
export function SettingsRow({ title, description, children, below, leading }: SettingsRowProps) {
  const id = useId();
  const described = description ? `${id}-description` : undefined;
  return (
    <div className="ui-settings__row">
      {leading && <span className="ui-settings__lead">{leading}</span>}
      <div className="ui-row-text">
        <span id={`${id}-title`} className="ui-row-text__title">{title}</span>
        {description && <span id={described} className="ui-row-text__description">{description}</span>}
      </div>
      {children && (
        <div className="ui-settings__control">
          {typeof children === 'function'
            ? children({ 'aria-labelledby': `${id}-title`, 'aria-describedby': described })
            : children}
        </div>
      )}
      {below && <div className="ui-settings__below">{below}</div>}
    </div>
  );
}
