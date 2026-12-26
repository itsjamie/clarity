import { useMemo } from 'react';

import { encodeQr } from '@/lib/qr/encode-qr';

/** A camera needs this much white around the code, counted in its squares. */
const BORDER = 4;

interface QrCodeProps {
  /** What a camera reads. It has room for 213 bytes. */
  text: string;
  /** What it is for: "QR code for linking a device". */
  label: string;
}

/** A code for the camera of another device, dark on a white card in every theme. Each square is a
 * whole number of pixels, so all edges are sharp. */
export function QrCode({ text, label }: QrCodeProps) {
  const rows = useMemo(() => encodeQr(text)?.rows, [text]);
  if (!rows) return null;
  const side = rows.length + 2 * BORDER;
  const width = side * Math.ceil(200 / rows.length);
  return (
    <svg className="ui-qr" role="img" aria-label={label} width={width} height={width} viewBox={`${-BORDER} ${-BORDER} ${side} ${side}`}>
      <path d={rows.map(drawRow).join('')} />
    </svg>
  );
}

/** What is dark in a row, from left to right. */
function drawRow(row: boolean[], y: number): string {
  const runs = row.map(Number).join('').matchAll(/1+/g);
  return Array.from(runs, ({ index, 0: { length } }) => `M${index} ${y}h${length}v1h-${length}z`).join('');
}
