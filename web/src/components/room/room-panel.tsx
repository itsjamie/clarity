import { useId, type ReactNode } from 'react';

export interface RoomPanelTabDefinition {
  id: string;
  label: string;
}

interface RoomPanelProps {
  tabs: readonly RoomPanelTabDefinition[];
  active: string;
  onSelect: (id: string) => void;
  meta?: string;
  children: ReactNode;
}

/** The room's right panel: a tab bar (Chat/Diagnostics/…) over one body. */
export function RoomPanel({ tabs, active, onSelect, meta, children }: RoomPanelProps) {
  const id = useId();
  return (
    <aside className="room-panel" aria-label="Room panel">
      <div className="room-panel__tabs" role="tablist" aria-label="Room tools">
        {tabs.map((tab, index) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            id={id + tab.id}
            aria-controls={id}
            tabIndex={active === tab.id ? 0 : -1}
            onKeyDown={(event) => {
              const next = event.key === 'ArrowRight' ? (index + 1) % tabs.length
                : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length
                : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
              const target = tabs[next];
              if (!target) return;
              event.preventDefault();
              onSelect(target.id);
              document.getElementById(id + target.id)?.focus();
            }}
            aria-selected={active === tab.id}
            className={active === tab.id ? 'room-panel__tab room-panel__tab--active' : 'room-panel__tab'}
            onClick={() => onSelect(tab.id)}
          >
            {tab.label}
          </button>
        ))}
        {meta ? <span className="room-panel__meta">{meta}</span> : null}
      </div>
      <div id={id} role="tabpanel" aria-labelledby={id + active} className="room-panel__body">{children}</div>
    </aside>
  );
}
