/** A few words as a picture. The browser's small window shows nothing but a video, so while a
 * screen is paused or on its way this takes its place there, and the window stays open. */
export function wordsPicture(words: string, ratio: number): { stream: MediaStream; stop: () => void } {
  const canvas = document.createElement('canvas');
  canvas.width = 960;
  canvas.height = Math.round(canvas.width / ratio);
  const context = canvas.getContext('2d');
  const stream = canvas.captureStream();
  const style = getComputedStyle(document.documentElement);
  const draw = () => {
    if (!context) return;
    context.fillStyle = style.getPropertyValue('--clarity-stage');
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.fillStyle = style.getPropertyValue('--clarity-text');
    context.font = '500 40px ' + style.getPropertyValue('--ui-font');
    context.textAlign = 'center';
    context.textBaseline = 'middle';
    context.fillText(words, canvas.width / 2, canvas.height / 2, canvas.width - 80);
  };
  draw();
  // Only a canvas that is drawn on sends a picture, and a window that opens later needs one too.
  const timer = window.setInterval(draw, 1_000);
  return {
    stream,
    stop() {
      window.clearInterval(timer);
      for (const track of stream.getTracks()) track.stop();
    },
  };
}
