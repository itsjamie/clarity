// Both scanlines are normalized to 960 pixels. The white marker spans
// 96 pixels over lime (red = 0). Locate it independently of its stripes.
export function motionPattern(marker: number[], stripes: number[]) {
  if (marker.length !== 960 || stripes.length !== 960) return;
  const left = marker.findIndex(red => red >= 128);
  const right = marker.reduce((last, red, i) => red >= 128 ? i : last, -1);
  if (left < 0 || left > 865 || Math.abs(right - left + 1 - 96) > 2) return;
  // Six black/white pairs. Skip the outermost pixel on each side
  // of each stripe to tolerate half-pixel offsets after scaling.
  let contrast = 0;
  for (let pair = 0; pair < 6; pair++) {
    const x = left + pair * 16;
    for (let i = 1; i <= 6; i++) contrast += stripes[x + i + 8]! - stripes[x + i]!;
  }
  return { left, contrast: contrast / (36 * 255) };
}

export function movingDetail(samples: ReturnType<typeof motionPattern>[]) {
  const clear = samples.flatMap(s => s && s.contrast >= 0.7 ? [s.left] : []);
  return Math.max(...clear) - Math.min(...clear) >= 16;
}
