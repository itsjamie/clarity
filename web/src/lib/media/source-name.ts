/** What kind of thing is on screen, as the browser reports it. */
const SURFACES: Partial<Record<string, SharedSource>> = {
  monitor: { name: 'Entire screen', sharing: 'Sharing your entire screen' },
  window: { name: 'Window', sharing: 'Sharing a window' },
  browser: { name: 'Browser tab', sharing: 'Sharing a browser tab' },
};

export interface SharedSource {
  /** On its own, such as "Entire screen". */
  name: string;
  /** In a sentence about you. */
  sharing: string;
}

/**
 * Names what is being shared. Chromium labels a capture with an internal id, so the kind of surface
 * comes first, and a label only counts when a person could have written it.
 */
export function sharedSource(displaySurface: string | undefined, label: string): SharedSource {
  const surface = SURFACES[displaySurface ?? ''];
  if (surface) return surface;
  const name = label.trim();
  return isHumanName(name)
    ? { name, sharing: `Sharing ${name}` }
    : { name: 'Screen', sharing: 'Sharing your screen' };
}

/** Not `screen:0:0`, `window:1234:0`, `web-contents-media-stream://1:2` or a long token. */
function isHumanName(label: string): boolean {
  return label !== '' && !/^[a-z][a-z-]*:[\d/]/iu.test(label) && !/^[\w+/={}-]{20,}$/u.test(label);
}
