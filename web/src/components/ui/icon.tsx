import { cx } from './cx';
import type { IconName } from './icon-names';

export type { IconName } from './icon-names';

const files = import.meta.glob<string>(
  '../../../../crates/clarity-desktop/assets/icons/*.svg',
  { query: '?raw', import: 'default', eager: true },
);

/** The shapes inside each file. The desktop tints white pixels; here they take the text color. */
const shapes = new Map(Object.entries(files).map(([path, source]) => [
  path.slice(path.lastIndexOf('/') + 1, -'.svg'.length),
  source
    .slice(source.indexOf('>') + 1, source.lastIndexOf('</svg>'))
    .trim()
    .replaceAll('white', 'currentColor'),
]));

interface IconProps {
  name: IconName;
  /** 16 or 18 in controls and rows, 20 to 24 in the call bar, 32 to 40 in empty states. */
  size?: number;
  className?: string;
}

/** A shared icon in the color of the text around it. Decorative: the control or row names it. */
export function Icon({ name, size = 18, className }: IconProps) {
  return (
    <svg
      className={cx('ui-icon', className)}
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      // Markup from this repository's own files, fixed at build time.
      dangerouslySetInnerHTML={{ __html: shapes.get(name) ?? '' }}
    />
  );
}
