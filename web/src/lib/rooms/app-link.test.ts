import examples from '@/generated/app-links.json';
import { deviceCode, groupCode, parseAppLink, shownDeviceCode, writeAppLink } from './app-link';

// The desktop app reads the same texts the same way.
describe('Links into groups and for devices', () => {
  it.each(examples.links)('reads $text', ({ text, link, written }) => {
    const read = parseAppLink(text);
    expect(read).toEqual(link);
    expect(read && writeAppLink(read)).toBe(written);
  });

  it.each(examples.groupCodes)('takes “$text” as the code of a group, or not', ({ text, code }) => {
    expect(groupCode(text)).toBe(code);
  });

  it.each(examples.deviceCodes)('takes “$text” as the code for a device, or not', ({ text, code }) => {
    expect(deviceCode(text)).toBe(code);
  });

  it('shows a code for a device in two halves, which can be typed like that', () => {
    expect(shownDeviceCode('K7QM4RTX9P')).toBe('K7QM4-RTX9P');
    expect(deviceCode(shownDeviceCode('K7QM4RTX9P'))).toBe('K7QM4RTX9P');
  });
});
