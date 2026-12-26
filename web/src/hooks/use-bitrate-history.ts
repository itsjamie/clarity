import { useEffect, useRef, useState } from 'react';

import { appendBitrateSample, BITRATE_SAMPLE_INTERVAL_MS, type BitrateSample } from '@/lib/metrics/bitrate-history';

/** How a rate went over the last half minute, once it is known. */
export function useBitrateHistory(bitrate: number | undefined, historyKey: string): readonly BitrateSample[] {
  const current = useRef(bitrate);
  const [samples, setSamples] = useState<readonly BitrateSample[]>([]);

  useEffect(() => {
    current.current = bitrate;
  }, [bitrate]);

  useEffect(() => {
    setSamples(appendBitrateSample([], current.current, Date.now()));
    const timer = window.setInterval(() => {
      setSamples((history) => appendBitrateSample(history, current.current, Date.now()));
    }, BITRATE_SAMPLE_INTERVAL_MS);

    return () => window.clearInterval(timer);
  }, [historyKey]);

  return samples;
}
