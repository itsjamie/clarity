import '@testing-library/jest-dom/vitest';
import './top-layer';
import { setMedia } from './media';

// jsdom lays nothing out, so it has nothing to observe. A test that is about
// sizes gives its own.
class Observer {
  observe() {}
  unobserve() {}
  disconnect() {}
}
window.ResizeObserver = Observer;
window.IntersectionObserver = Observer as unknown as typeof IntersectionObserver;
document.elementFromPoint = () => null;
// It draws nothing either, and complains each time.
HTMLCanvasElement.prototype.getContext = () => null;

// A new test starts with a fresh profile. A reload within a test keeps it.
beforeEach(() => localStorage.clear());
afterEach(() => setMedia());
