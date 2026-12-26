import { useCallback, useEffect, useState, type RefObject } from 'react';

type IPhoneVideo = HTMLVideoElement & { webkitEnterFullscreen?: () => void };

/** The browser says no when it wants a press first. The view then stays as it is. */
function ignore() {}

/** Whether a part of the page fills the display, and what changes that. On an
 * iPhone only the video in it can. */
export function useFullScreen(part: RefObject<HTMLElement | null>, video: RefObject<HTMLVideoElement | null>) {
  const [full, setFull] = useState(false);
  useEffect(() => {
    const look = () => setFull(!!part.current && document.fullscreenElement === part.current);
    document.addEventListener('fullscreenchange', look);
    return () => document.removeEventListener('fullscreenchange', look);
  }, [part]);
  const toggle = useCallback(() => {
    const phone: IPhoneVideo | null = video.current;
    if (document.fullscreenElement) void document.exitFullscreen().catch(ignore);
    else if (part.current?.requestFullscreen) void part.current.requestFullscreen().catch(ignore);
    else phone?.webkitEnterFullscreen?.();
  }, [part, video]);
  return [full, toggle] as const;
}
