import { deviceName } from './device-name';
import { DEFAULT_DEVICE_LABEL } from './identity-store';

const browser = (userAgent: string, more: object = {}) => ({ userAgent, maxTouchPoints: 0, ...more });
const nameOf = (agent: Parameters<typeof deviceName>[1], label = DEFAULT_DEVICE_LABEL) => deviceName(label, agent);
const hints = (model: string | Error, ...brands: string[]) => ({
  brands: brands.map(brand => ({ brand })),
  getHighEntropyValues: () => model instanceof Error ? Promise.reject(model) : Promise.resolve({ model }),
});

const android = 'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36';
const windows = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36';
const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15';

it('takes the model of a phone that tells it', async () => {
  await expect(nameOf(browser(android, { userAgentData: hints('Pixel 9', 'Google Chrome') }))).resolves.toBe('Pixel 9, Chrome');
  // A computer has no model, and a browser may refuse to say.
  await expect(nameOf(browser(windows, { userAgentData: hints('', 'Google Chrome') }))).resolves.toBe('Windows, Chrome');
  await expect(nameOf(browser(android, { userAgentData: hints(new Error('denied')) }))).resolves.toBe('Android, Chrome');
});

it.each([
  ['iPhone, Safari', 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1'],
  ['iPhone, Chrome', 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/140.0.0.0 Mobile/15E148 Safari/604.1'],
  ['iPhone, Firefox', 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/140.0 Mobile/15E148 Safari/604.1'],
  ['Android, Chrome', android],
  ['Android, Samsung Internet', 'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/28.0 Chrome/130.0.0.0 Mobile Safari/537.36'],
  ['Android, Firefox', 'Mozilla/5.0 (Android 15; Mobile; rv:140.0) Gecko/140.0 Firefox/140.0'],
  ['Windows, Chrome', windows],
  ['Windows, Edge', windows + ' Edg/140.0.0.0'],
  ['Windows, Opera', windows + ' OPR/120.0.0.0'],
  ['Mac, Safari', mac],
  ['Linux, Firefox', 'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0'],
  ['Chromebook, Chrome', 'Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36'],
])('names %s', async (name, userAgent) => {
  await expect(nameOf(browser(userAgent))).resolves.toBe(name);
});

it('tells an iPad from a Mac, and Brave from Chrome', async () => {
  await expect(nameOf(browser(mac, { maxTouchPoints: 5 }))).resolves.toBe('iPad, Safari');
  await expect(nameOf(browser(windows, { userAgentData: hints('', 'Chromium', 'Brave') }))).resolves.toBe('Windows, Brave');
});

it('prefers the name that somebody chose in Settings', async () => {
  await expect(nameOf(browser(windows), 'Work laptop')).resolves.toBe('Work laptop');
  await expect(nameOf(browser(windows), '   ')).resolves.toBe('Windows, Chrome');
});

it('sends only what the server takes as a name', async () => {
  await expect(nameOf(browser('Something else'))).resolves.toBeUndefined();
  await expect(nameOf(browser(android, { userAgentData: hints('A\u202E' + 'x'.repeat(60)) }))).resolves.toBe('A' + 'x'.repeat(39));
});
