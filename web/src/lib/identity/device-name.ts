import { DEFAULT_DEVICE_LABEL } from './identity-store';
import { shareableName } from './profile-name';

/** Only some browsers have the second part, and only they tell the model. */
interface Agent extends Pick<Navigator, 'userAgent' | 'maxTouchPoints'> {
  userAgentData?: {
    brands: readonly { brand: string }[];
    getHighEntropyValues: (hints: string[]) => Promise<{ model?: string }>;
  };
}

/** The first that fits. Many a browser also names the ones it descends from. */
const systems: [RegExp, string][] = [
  [/iPhone|iPod/, 'iPhone'], [/iPad/, 'iPad'], [/Android/, 'Android'], [/CrOS/, 'Chromebook'],
  [/Windows/, 'Windows'], [/Macintosh/, 'Mac'], [/Linux|X11/, 'Linux'],
];
const browsers: [RegExp, string][] = [
  [/Brave/, 'Brave'], [/Edg(?:A|iOS)?\//, 'Edge'], [/OPR\/|OPT\//, 'Opera'], [/SamsungBrowser\//, 'Samsung Internet'],
  [/Firefox\/|FxiOS\//, 'Firefox'], [/Chrome\/|CriOS\//, 'Chrome'], [/Safari\//, 'Safari'],
];
const first = (known: [RegExp, string][], text: string) => known.find(([pattern]) => pattern.test(text))?.[1];

/** What the list of linked devices calls this browser, such as "Pixel 9,
 * Chrome". Nothing if it gives no hint. The label is what Settings has for this
 * device, and one that somebody chose there wins. */
export async function deviceName(label: string, agent: Agent = navigator): Promise<string | undefined> {
  const chosen = label === DEFAULT_DEVICE_LABEL ? '' : shareableName(label);
  if (chosen) return chosen;
  const { userAgent, maxTouchPoints, userAgentData } = agent;
  // An iPad says that it is a Mac, but no Mac has a touchscreen.
  const pad = /Macintosh/.test(userAgent) && maxTouchPoints > 1;
  const model = await userAgentData?.getHighEntropyValues(['model']).then(hints => hints.model, () => undefined);
  const system = model || (pad ? 'iPad' : first(systems, userAgent));
  const browser = first(browsers, [userAgent, ...userAgentData?.brands.map(({ brand }) => brand) ?? []].join(' '));
  return shareableName([system, browser].filter(Boolean).join(', ')) || undefined;
}
