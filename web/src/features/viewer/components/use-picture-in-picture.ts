import { useCallback, useEffect, useState, type RefObject } from 'react';

/**
 * The browser's small window over everything else. It stays open until somebody closes it or this
 * viewer is no longer `inside`. `toggle` is `null` where the browser has no such window.
 */
export function usePictureInPicture(video: RefObject<HTMLVideoElement | null>, inside: boolean) {
  const [shown, setShown] = useState(false);

  useEffect(() => {
    const element = video.current;
    if (!element || !inside) return;
    const report = () => setShown(document.pictureInPictureElement === element);
    element.addEventListener('enterpictureinpicture', report);
    element.addEventListener('leavepictureinpicture', report);
    return () => {
      element.removeEventListener('enterpictureinpicture', report);
      element.removeEventListener('leavepictureinpicture', report);
      leave(element);
      setShown(false);
    };
  }, [inside, video]);

  const toggle = useCallback(() => {
    const element = video.current;
    if (!element) return;
    if (document.pictureInPictureElement === element) return leave(element);
    void element.requestPictureInPicture()
      // The viewer may have left while the window opened.
      .then(() => { if (!element.isConnected) leave(element); })
      .catch(() => undefined);
  }, [video]);

  return { shown, toggle: document.pictureInPictureEnabled ? toggle : null };
}

function leave(element: HTMLVideoElement): void {
  if (document.pictureInPictureElement === element) void document.exitPictureInPicture().catch(() => undefined);
}
