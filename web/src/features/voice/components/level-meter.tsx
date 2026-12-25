import type { CSSProperties } from 'react';

/** How loud the microphone is, in percent. */
export function LevelMeter({ level }: { level: number }) {
  return <span role="meter" aria-label="Microphone level" aria-valuemin={0} aria-valuemax={100} aria-valuenow={level}
    className="level-meter" style={{ '--level': level + '%' } as CSSProperties} />;
}
