import { renderToStaticMarkup } from 'react-dom/server';

import { Icon, type IconName } from '@/components/ui/icon';

/** Whether this is the icon in there. Icons are for the eye only, so nothing names them in the page. */
export function hasIcon(place: Element, name: IconName): boolean {
  const box = document.createElement('div');
  box.innerHTML = renderToStaticMarkup(<Icon name={name} />);
  return place.querySelector('svg')?.innerHTML === box.firstElementChild!.innerHTML;
}
