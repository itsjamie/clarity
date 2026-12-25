/*
 * jsdom has no top layer. This adds the part of it that behavior depends on: popovers can be seen
 * once they are shown, and a modal dialog takes focus, gives it back, and is asked to cancel by an
 * Esc that nothing prevented. Both leave the top layer when they move in the page.
 */

interface Modal {
  dialog: HTMLDialogElement;
  before: Element | null;
}

/** Open modal dialogs, the top one last. */
let modals: Modal[] = [];

HTMLDialogElement.prototype.showModal = function showModal() {
  if (this.open) throw new DOMException('The dialog is already open.', 'InvalidStateError');
  modals.push({ dialog: this, before: document.activeElement });
  this.open = true;
  this.querySelector<HTMLElement>('button, input, select, textarea, a[href]')?.focus();
};

HTMLDialogElement.prototype.close = function close() {
  if (!this.open) return;
  const modal = modals.find(({ dialog }) => dialog === this);
  modals = modals.filter(({ dialog }) => dialog !== this);
  this.open = false;
  if (modal?.before instanceof HTMLElement) modal.before.focus();
  queueMicrotask(() => this.dispatchEvent(new Event('close')));
};

/** Popovers that are shown. */
const popovers = new Set<HTMLElement>();

// jsdom's own style sheet hides every popover, because it cannot tell which ones are open.
HTMLElement.prototype.showPopover = function showPopover() {
  popovers.add(this);
  this.style.display = 'block';
};

HTMLElement.prototype.hidePopover = function hidePopover() {
  popovers.delete(this);
  this.style.display = '';
};

// A dialog keeps its `open` attribute then, although it is not modal any more.
for (const name of ['appendChild', 'insertBefore'] as const) {
  const place = Node.prototype[name] as (this: Node, node: Node, ...rest: unknown[]) => Node;
  Object.defineProperty(Node.prototype, name, { configurable: true, writable: true, value(this: Node, node: Node, ...rest: unknown[]) {
    if (node.isConnected) {
      modals = modals.filter(({ dialog }) => !node.contains(dialog));
      for (const popover of popovers) if (node.contains(popover)) popover.hidePopover();
    }
    return place.call(this, node, ...rest);
  } });
}

const { matches } = Element.prototype;
Element.prototype.matches = function matchesTopLayer(selector: string) {
  if (selector === ':popover-open') return popovers.has(this as HTMLElement);
  if (selector === ':modal') return modals.some(({ dialog }) => dialog === this);
  return matches.call(this, selector);
};

// Wraps the dispatch because Esc acts after every listener, even when one stops the event.
const dispatch = EventTarget.prototype.dispatchEvent;
EventTarget.prototype.dispatchEvent = function dispatchEvent(event) {
  const allowed = dispatch.call(this, event);
  if (allowed && event.type === 'keydown' && (event as KeyboardEvent).key === 'Escape') {
    modals = modals.filter(({ dialog }) => dialog.isConnected);
    const top = modals.at(-1)?.dialog;
    if (top?.dispatchEvent(new Event('cancel', { cancelable: true }))) top.close();
  }
  return allowed;
};

export {};
