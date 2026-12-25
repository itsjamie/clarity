/**
 * The item a key moves to, or null when the key means nothing to a menu. `at` is the focused item,
 * or -1 while the menu itself has focus. `typed` is what was typed in quick succession, this key
 * included. One letter, or the same letter again, walks through the items that start with it.
 * `lines` says for each item which line it is on. Items on the same line are one step for the up
 * and down arrows, and the left and right ones move between them.
 */
export function nextMenuItem(
  labels: readonly string[],
  at: number,
  key: string,
  typed: string,
  lines: readonly number[] = labels.map((_, index) => index),
): number | null {
  const last = labels.length - 1;
  if (last < 0) return null;
  const line = lines[at] ?? -1;
  const aside = (step: number) => {
    const item = at + step;
    if (at < 0 || lines.indexOf(line) === lines.lastIndexOf(line)) return null;
    if (lines[item] === line) return item;
    return step > 0 ? lines.indexOf(line) : lines.lastIndexOf(line);
  };
  switch (key) {
    case 'ArrowDown':
      return Math.max(0, lines.findIndex((other) => other > line));
    case 'ArrowUp':
      return lines.indexOf(line > 0 ? line - 1 : lines[last]!);
    case 'ArrowRight':
      return aside(1);
    case 'ArrowLeft':
      return aside(-1);
    case 'Home':
    case 'PageUp':
      return 0;
    case 'End':
    case 'PageDown':
      return last;
    default:
      return typed === '' ? null : match(labels, at, typed.toLocaleLowerCase());
  }
}

function match(labels: readonly string[], at: number, typed: string): number | null {
  const letters = [...typed];
  const walking = letters.every((letter) => letter === letters[0]);
  const wanted = walking ? letters[0]! : typed;
  const from = Math.max(0, walking ? at + 1 : at);
  for (let step = 0; step < labels.length; step++) {
    const index = (from + step) % labels.length;
    if (labels[index]!.trim().toLocaleLowerCase().startsWith(wanted)) return index;
  }
  return null;
}
