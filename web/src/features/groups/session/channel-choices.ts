import { browserStorage } from '@/lib/storage/browser-storage';
import type { ChannelChoice, Places } from './place-machine';

// localStorage already separates server origins. Each groups account has its
// own choices here. History, invitations and direct messages stay out of it.
const key = (account: string) => 'clarity:groups:channels:' + account;

export function loadChannels(account: string): Record<string, ChannelChoice> {
  try {
    return parseChannels(browserStorage('localStorage').getItem(key(account)));
  } catch {
    return {};
  }
}

function parseChannels(raw: string | null): Record<string, ChannelChoice> {
  const choices = Object.create(null) as Record<string, ChannelChoice>;
  try {
    const saved: unknown = JSON.parse(raw ?? '{}');
    if (saved && typeof saved === 'object' && !Array.isArray(saved)) {
      for (const [group, value] of Object.entries(saved)) {
        const item = value as Partial<ChannelChoice> | null;
        if (group && typeof item?.id === 'string' && item.id && (item.kind === 'text' || item.kind === 'voice')) {
          choices[group] = { kind: item.kind, id: item.id };
        }
      }
    }
  } catch { /* Ignore unreadable JSON. */ }
  return choices;
}

export function saveChannels(account: string, before: Places['channels'], after: Places['channels']) {
  // Keep choices made in other tabs for groups this tab hasn't changed.
  try {
    const storage = browserStorage('localStorage');
    const saved = parseChannels(storage.getItem(key(account)));
    for (const [group, channel] of Object.entries(before)) {
      const prior = saved[group];
      if (!Object.hasOwn(after, group) && prior?.kind === channel.kind && prior.id === channel.id) delete saved[group];
    }
    for (const [group, channel] of Object.entries(after)) if (before[group] !== channel) saved[group] = channel;
    storage.setItem(key(account), JSON.stringify(saved));
  } catch { /* The current tab still remembers its choices. */ }
}
