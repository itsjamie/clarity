interface SpinnerProps {
  /** What is happening, for screen readers. Leave it out when words beside the spinner say it. */
  label?: string;
  size?: number;
}

/** Something is running. Never the only sign of what: put words beside it when it fills a view. */
export function Spinner({ label, size = 16 }: SpinnerProps) {
  return (
    <span className="ui-spinner" role={label ? 'status' : undefined} aria-hidden={label ? undefined : true}>
      <svg viewBox="0 0 16 16" width={size} height={size} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round">
        <circle cx="8" cy="8" r="6.5" opacity=".25" />
        <path d="M8 1.5A6.5 6.5 0 0 1 14.5 8" />
      </svg>
      {label && <span className="sr-only">{label}</span>}
    </span>
  );
}

interface SkeletonProps {
  rows?: number;
  /** Leaves room for a picture this wide before each row. */
  avatar?: number;
  label?: string;
}

/** Stands in for rows that are loading for the first time. Known content stays instead. */
export function Skeleton({ rows = 3, avatar, label = 'Loading' }: SkeletonProps) {
  return (
    <div className="ui-skeleton" role="status">
      <span className="sr-only">{label}</span>
      {Array.from({ length: rows }, (_, row) => (
        <div key={row} className="ui-skeleton__row" aria-hidden="true">
          {avatar && <span className="ui-skeleton__avatar" style={{ width: avatar, height: avatar }} />}
          <span className="ui-skeleton__line" />
        </div>
      ))}
    </div>
  );
}
