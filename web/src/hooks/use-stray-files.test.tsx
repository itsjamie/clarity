import { createEvent, fireEvent, renderHook } from '@testing-library/react';
import { expect, it } from 'vitest';
import { useStrayFiles } from './use-stray-files';

const drop = (types: string[]) => {
  const event = createEvent.drop(document.body, { dataTransfer: { types, dropEffect: 'copy' } });
  fireEvent(document.body, event);
  return event;
};

it('keeps the app open when a file misses its place, and lets go of everything else', () => {
  const { unmount } = renderHook(() => useStrayFiles());
  expect(drop(['Files']).defaultPrevented).toBe(true);
  expect(drop(['text/plain']).defaultPrevented).toBe(false);
  unmount();
  expect(drop(['Files']).defaultPrevented).toBe(false);
});
