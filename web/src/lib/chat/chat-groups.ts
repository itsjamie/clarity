import type { ChatEntry } from './chat-log';

/** Messages further apart than this start a new group, with their own time. */
const GROUP_MS = 5 * 60_000;

/** What one person wrote in a row, or a line about the room itself. */
export type ChatGroup =
  | { kind: 'system'; id: number; text: string; at: number }
  | { kind: 'messages'; id: number; sender: string; self: boolean; at: number; lines: ChatLine[] };

export interface ChatLine {
  id: number;
  text: string;
}

export function groupChat(entries: readonly ChatEntry[]): ChatGroup[] {
  const groups: ChatGroup[] = [];
  let latest = 0;
  for (const entry of entries) {
    const last = groups.at(-1);
    if (entry.kind === 'system') {
      groups.push(entry);
    } else if (
      last?.kind === 'messages' && last.sender === entry.sender && last.self === entry.self &&
      entry.at - latest < GROUP_MS
    ) {
      last.lines.push({ id: entry.id, text: entry.text });
    } else {
      const { id, sender, self, at, text } = entry;
      groups.push({ kind: 'messages', id, sender, self, at, lines: [{ id, text }] });
    }
    latest = entry.at;
  }
  return groups;
}
