import { browserStorage } from './browser-storage';

const names = ['localStorage', 'sessionStorage'] as const;

afterEach(() => {
  vi.restoreAllMocks();
  names.forEach((name) => window[name].clear());
});

it('is the storage of the browser', () => {
  for (const name of names) {
    browserStorage(name).setItem('kept', name);
    expect(window[name].getItem('kept')).toBe(name);
  }
});

it.each([
  ['blocks site data', () => { throw new DOMException('Access is denied for this document.', 'SecurityError'); }],
  ['has none', () => null as never],
])('lasts as long as the page in a browser that %s', (_, look) => {
  for (const name of names) vi.spyOn(window, name, 'get').mockImplementation(look);
  browserStorage('localStorage').setItem('kept', 'here');
  expect(browserStorage('localStorage').getItem('kept')).toBe('here');
  expect(browserStorage('sessionStorage').getItem('kept')).toBeNull();
  browserStorage('localStorage').removeItem('kept');
  expect(browserStorage('localStorage').getItem('kept')).toBeNull();
});
