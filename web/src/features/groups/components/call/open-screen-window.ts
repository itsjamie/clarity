import type { ScreenPlace } from './screen-window-machine';

/** Open synchronously with the press. Only the new blank document receives
 * the player. No invitation, user name or track ID goes in the URL. */
export function openScreenWindow(slot: number): ScreenPlace {
  const width = Math.max(320, Math.min(480, Math.floor(window.innerWidth / 2) - 16));
  const height = Math.round(width * 9 / 16) + 44;
  const left = window.screenX + (slot % 2 ? 8 : Math.max(8, window.innerWidth - width - 16));
  const top = window.screenY + (slot >= 2 ? 8 : Math.max(8, window.innerHeight - height - 48));
  let host: Window | null = null;
  try {
    host = window.open('', '_blank', `popup=yes,resizable=yes,width=${width},height=${height},left=${left},top=${top}`);
    if (!host) return { kind: 'blocked', host: {} };
    host.opener = null;
    const doc = host.document;
    doc.documentElement.lang = document.documentElement.lang;
    // Use the call's already-loaded rules. A blank window can start playing
    // before (or without) loading a second copy of the production CSS.
    for (const sheet of document.styleSheets) {
      if (sheet.disabled) continue;
      try {
        const style = doc.createElement('style');
        style.media = sheet.media.mediaText;
        style.textContent = Array.from(sheet.cssRules, rule => rule.cssText).join('\n');
        doc.head.appendChild(style);
      } catch {
        // Some browsers restrict access to third-party stylesheets.
        if (!sheet.href) continue;
        const link = doc.createElement('link');
        link.rel = 'stylesheet';
        link.href = sheet.href;
        doc.head.appendChild(link);
      }
    }
    return { kind: 'popup', host, slot, body: doc.body };
  } catch {
    host?.close();
    return { kind: 'blocked', host: {} };
  }
}
