/** jsdom lays nothing out. This gives every list of messages a view of 300
 * pixels and every message in it a height of 100, so a test can scroll. It may
 * change both. Something hidden or gone has no size, like in a browser. It
 * lasts until the end of the test. */
export function layMessages() {
  const sizes = { view: 300, row: 100 };
  const tops = new WeakMap<Element, number>();
  const rows = (list: Element) => [...list.querySelectorAll('[data-message]')];
  const isList = (element: Element) => element.classList.contains('history__scroll');
  const shown = (element: Element) => element.isConnected && !element.closest('[hidden]');
  const own = (target: object, name: string, property: PropertyDescriptor) => {
    const before = Object.getOwnPropertyDescriptor(target, name)!;
    Object.defineProperty(target, name, { configurable: true, ...property });
    onTestFinished(() => { Object.defineProperty(target, name, before); });
  };
  own(Element.prototype, 'clientHeight', { get(this: Element) { return isList(this) && shown(this) ? sizes.view : 0; } });
  own(Element.prototype, 'scrollHeight', { get(this: Element) { return isList(this) && shown(this) ? rows(this).length * sizes.row : 0; } });
  // An editor fills its message.
  own(HTMLElement.prototype, 'offsetHeight', { get(this: HTMLElement) { return this.matches('[data-message], [data-message] form') && shown(this) ? sizes.row : 0; } });
  own(Element.prototype, 'scrollTop', {
    get(this: Element) { return tops.get(this) ?? 0; },
    set(this: Element, top: number) { tops.set(this, Math.max(0, Math.min(top, this.scrollHeight - this.clientHeight))); },
  });
  own(Element.prototype, 'getBoundingClientRect', { value(this: HTMLElement) {
    const list = this.closest('.history__scroll');
    const message = this.closest('[data-message]');
    return new DOMRect(0, list && message ? rows(list).indexOf(message) * sizes.row - list.scrollTop : 0, 0, this.offsetHeight);
  } });
  return sizes;
}
