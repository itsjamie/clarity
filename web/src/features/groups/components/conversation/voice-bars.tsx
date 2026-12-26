import { memo } from 'react';

/** How loud a voice message is, one bar for each level from 0 to 31. Where there
 * is `room` for more of them, they stand at its end. */
export const VoiceBars = memo(function VoiceBars({ levels, room = levels.length }: { levels: readonly number[]; room?: number }) {
  // The ends of the lines are round, so silence is a dot.
  const path = levels.map((level, bar) => {
    const half = Math.max(0.01, level / 31 * 14);
    return 'M' + (room - levels.length + bar + 0.5) + ' ' + (16 - half) + 'v' + 2 * half;
  }).join('');
  return <svg className="voice__bars" viewBox={'0 0 ' + room + ' 32'} preserveAspectRatio="none" aria-hidden="true"><path d={path} /></svg>;
});
