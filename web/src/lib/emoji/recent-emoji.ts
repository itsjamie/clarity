import { loadAppSettings, saveAppSettings } from '@/lib/settings/app-settings';

/** Two lines of the panel that offers them again. */
const KEPT = 16;

/** Remembers on this device that someone wrote or reacted with an emoji. */
export function rememberEmoji(text: string) {
  const others = loadAppSettings().recentEmoji.filter((other) => other !== text);
  try {
    saveAppSettings({ recentEmoji: [text, ...others].slice(0, KEPT) });
  } catch {
    // A full storage must not cost the emoji itself.
  }
}
