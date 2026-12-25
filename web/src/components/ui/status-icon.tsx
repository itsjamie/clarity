import { shownCount } from './count-words';
import { Icon, type IconName } from './icon';
import { Tooltip } from './tooltip';

interface StatusIconProps {
  icon: IconName;
  /** What the icon means: "Muted", "Deafened". It is read out, and the tooltip shows it. */
  label: string;
  tone?: 'neutral' | 'warning';
  /** A number that asks for nothing, as quiet as the icon. The label says it as well. */
  count?: number;
}

/** A small state at the end of a row, such as a crossed out microphone. */
export function StatusIcon({ icon, label, tone = 'neutral', count = 0 }: StatusIconProps) {
  return (
    <Tooltip label={label}>
      <span className={`ui-status-icon ui-status-icon--${tone}`}>
        <Icon name={icon} size={16} />
        {count > 0 && <span aria-hidden="true">{shownCount(count)}</span>}
        <span className="sr-only">{label}</span>
      </span>
    </Tooltip>
  );
}
