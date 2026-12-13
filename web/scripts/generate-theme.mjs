// Export the native palette before its conversion to sRGB. Fail if a field
// stops using literal coordinates so CI never silently drops a color.
import { readFile, writeFile } from 'node:fs/promises';

const root = new URL('../', import.meta.url);
const theme = await readFile(new URL('../crates/clarity-desktop/src/theme.rs', root), 'utf8');
const css = ['/* Generated from theme.rs by pnpm generate:theme. */', ':root {'];
function variable(key, value) {
  css.push('  --clarity-' + key.toLowerCase().replaceAll('_', '-') + ': ' + value + ';');
}
const colors = new Map();
for (const [, key, fn, args] of theme.matchAll(/(\w+): (oklch(?:_a)?|white_alpha)\(([0-9.,\s]+)\)/gu)) {
  const coords = args.split(',').map(Number);
  const [l, c, h, alpha] = fn === 'white_alpha' ? [1, 0, 0, coords[0]] : coords;
  const opacity = alpha === undefined ? '' : ' / ' + alpha;
  colors.set(key, 'oklch(' + [l, c, h].join(' ') + opacity + ')');
}
for (const [, field] of theme.matchAll(/pub (\w+): Color32,/gu)) {
  if (!colors.has(field)) throw new Error('Missing native color ' + field);
  variable(field, colors.get(field));
}
for (const [, key, value] of theme.matchAll(/pub const (\w+): (?:u8|f32) = ([0-9.]+);/gu)) {
  variable(key, Number(value) + 'px');
}
css.push('}');
await writeFile(new URL('src/styles/theme-values.css', root), css.join('\n') + '\n');
