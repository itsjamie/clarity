import { group, member, you } from '@/testing/groups-server';
import { looksOffline, showMe, showsMe } from './visibility';

it('counts as shown only with everything that members could see', () => {
  const calls = { voiceEnabled: true };
  expect(showsMe(group())).toBe(false);
  expect(showsMe(group({ showPresence: true, showVoice: false }))).toBe(true);
  expect(showsMe(group({ ...calls, showPresence: true, showVoice: false }))).toBe(false);
  expect(showsMe(group({ ...calls, showPresence: true, showVoice: true }))).toBe(true);
});

it('changes both at once', () => {
  expect(showMe('g', true)).toEqual({ type: 'setPresence', groupId: 'g', visible: true, includeVoice: true });
  expect(showMe('g', false)).toEqual({ type: 'setPresence', groupId: 'g', visible: false, includeVoice: false });
});

it('knows when nobody can tell that you are here', () => {
  expect(looksOffline(group(), member(you))).toBe(true);
  expect(looksOffline(group(), member(you, { online: true }))).toBe(false);
  expect(looksOffline(group({ showPresence: true }), member(you))).toBe(false);
});
