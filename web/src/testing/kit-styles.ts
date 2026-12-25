import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const read = (name: string) => readFileSync(join(import.meta.dirname, '../styles', name), 'utf8');

/**
 * Gives the page of a test the kit's own style sheets. Importing them there gives an empty file.
 * jsdom then knows which rule wins, but still has no layout. It always has a mouse, so `touch`
 * makes the rules for fingers match that.
 */
export function applyKitStyles({ touch = false } = {}): void {
  const sheets = [
    read('theme-values.css'),
    read('index.css').replace(/^@import .+$/gmu, ''),
    `@layer kit { ${read('ui.css')} }`,
  ].join('\n');
  const style = document.createElement('style');
  style.textContent = touch ? sheets.replaceAll('(pointer: coarse)', '(pointer: fine)') : sheets;
  document.head.append(style);
  onTestFinished(() => style.remove());
}
