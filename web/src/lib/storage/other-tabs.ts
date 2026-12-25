/** Runs when another tab of this browser wrote or removed this key. A tab that
 * only knows its own copy would write the old one back over the new one. */
export function onOtherTab(storage: unknown, key: string, changed: () => void): void {
  window.addEventListener('storage', (event) => {
    if (event.storageArea === storage && (event.key === key || event.key === null)) changed();
  });
}
