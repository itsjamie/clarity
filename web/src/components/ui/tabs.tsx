import { useId, type KeyboardEvent, type ReactNode } from 'react';

interface TabsProps<T extends string> {
  /** Names the set of tabs for screen readers. */
  label: string;
  value: T;
  tabs: readonly { value: T; label: string; badge?: ReactNode }[];
  onChange: (value: T) => void;
  /** At the end of the tab bar. */
  trailing?: ReactNode;
  /** The content of the current tab. */
  children: ReactNode;
}

/** A panel with a few pages. Left and right arrows switch between them. */
export function Tabs<T extends string>({ label, value, tabs, onChange, trailing, children }: TabsProps<T>) {
  const id = useId();
  const move = (event: KeyboardEvent<HTMLElement>) => {
    const at = tabs.findIndex((tab) => tab.value === value);
    const last = tabs.length - 1;
    const to = { ArrowRight: at === last ? 0 : at + 1, ArrowLeft: at <= 0 ? last : at - 1, Home: 0, End: last }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    onChange(tabs[to]!.value);
    event.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')[to]!.focus();
  };
  return (
    <div className="ui-tabs">
      <div className="ui-tabs__bar">
        <div role="tablist" aria-label={label} className="ui-tabs__list" onKeyDown={move}>
          {tabs.map((tab) => (
            <button
              key={tab.value}
              type="button"
              role="tab"
              id={`${id}-${tab.value}`}
              // The badge describes the tab, so the name stays the same.
              aria-label={tab.label}
              aria-describedby={tab.badge ? `${id}-${tab.value}-badge` : undefined}
              aria-selected={tab.value === value}
              aria-controls={`${id}-panel`}
              tabIndex={tab.value === value ? 0 : -1}
              className="ui-tabs__tab"
              onClick={() => onChange(tab.value)}
            >
              {tab.label}
              {tab.badge && <span id={`${id}-${tab.value}-badge`} className="ui-tabs__badge">{tab.badge}</span>}
            </button>
          ))}
        </div>
        {trailing}
      </div>
      <div role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-${value}`} className="ui-tabs__panel">
        {children}
      </div>
    </div>
  );
}
