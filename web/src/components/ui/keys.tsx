import { keyCaps } from './shortcut';

/** The keys that do the same as a control. `aria-keyshortcuts` tells screen readers. */
export function Keys({ shortcut }: { shortcut: string }) {
  return (
    <span className="ui-keys" aria-hidden="true">
      {keyCaps(shortcut).map((key) => <kbd key={key}>{key}</kbd>)}
    </span>
  );
}
