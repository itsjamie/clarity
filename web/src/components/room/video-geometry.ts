/** All of the picture, no empty edges, or one pixel for one pixel. */
export type DisplayMode = 'fit' | 'fill' | 'actual';

export function contentBox(video: HTMLVideoElement, mode: DisplayMode) {
  const { clientWidth, clientHeight, videoWidth, videoHeight } = video;
  const scale = (mode === 'fill' ? Math.max : Math.min)(clientWidth / videoWidth, clientHeight / videoHeight);
  const width = videoWidth * scale;
  const height = videoHeight * scale;
  return { width, height, left: (clientWidth - width) / 2, top: (clientHeight - height) / 2 };
}

export function framePoint(video: HTMLVideoElement, mode: DisplayMode, x: number, y: number) {
  const rect = video.getBoundingClientRect();
  const box = contentBox(video, mode);
  if (!(box.width > 0 && box.height > 0)) return null;
  const u = (x - rect.left - box.left) / box.width;
  const v = (y - rect.top - box.top) / box.height;
  return u >= 0 && u <= 1 && v >= 0 && v <= 1 ? { x: u, y: v } : null;
}
