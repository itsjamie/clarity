import { render } from '@testing-library/react';

import { Icon } from './icon';
import { ICON_NAMES } from './icon-names';

const files = Object.entries(import.meta.glob<string>(
  '../../../../crates/clarity-desktop/assets/icons/*.svg',
  { query: '?raw', import: 'default', eager: true },
)).map(([path, source]) => ({ name: path.split('/').at(-1)!.replace('.svg', ''), source }));

describe('Icon', () => {
  it('has a name for every shared file, and a file for every name', () => {
    expect([...ICON_NAMES]).toEqual(files.map(({ name }) => name).sort());
  });

  it.each(ICON_NAMES)('draws %s in the color of the text around it', (name) => {
    const { container } = render(<Icon name={name} />);
    const svg = container.querySelector('svg')!;
    expect(svg.childElementCount).toBeGreaterThan(0);
    expect(svg.outerHTML).not.toMatch(/white|#[\da-f]{3}/iu);
    expect(svg).toHaveAttribute('aria-hidden', 'true');
  });

  // The component draws its own <svg> tag and inserts what is inside the file as markup.
  it.each(files)('$name holds only shapes, on the shared grid and stroke', ({ source }) => {
    const svg = new DOMParser().parseFromString(source, 'image/svg+xml').documentElement;
    expect(Object.fromEntries([...svg.attributes].map(({ name, value }) => [name, value]))).toEqual({
      xmlns: 'http://www.w3.org/2000/svg', viewBox: '0 0 24 24', width: '24', height: '24', fill: 'none',
      stroke: 'white', 'stroke-width': '1.8', 'stroke-linecap': 'round', 'stroke-linejoin': 'round',
    });
    for (const shape of svg.querySelectorAll('*')) {
      expect(['g', 'path', 'circle', 'rect']).toContain(shape.tagName);
      expect(shape.getAttributeNames().join(' ')).not.toMatch(/\bon|href|style/u);
    }
  });
});
