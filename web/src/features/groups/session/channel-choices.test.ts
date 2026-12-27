import { loadChannels, saveChannels } from './channel-choices';

const plans = { kind: 'text', id: 'plans' } as const;
const lounge = { kind: 'voice', id: 'lounge' } as const;

it('ignores unreadable channel choices and keeps the valid ones', () => {
  const key = 'clarity:groups:channels:me';
  for (const invalid of ['bad JSON', '[]', 'null', '5']) {
    localStorage.setItem(key, invalid);
    expect(loadChannels('me')).toEqual({});
  }
  localStorage.setItem(key, JSON.stringify({
    crew: lounge, empty: { kind: 'voice', id: '' }, unknown: { kind: 'video', id: 'screen' }, broken: null, stale: 'chat',
  }));
  expect(loadChannels('me')).toEqual({ crew: lounge });
});

it('does not overwrite other groups when a read fails but writes still work', () => {
  saveChannels('me', {}, { crew: lounge });
  const read = vi.spyOn(Storage.prototype, 'getItem').mockImplementationOnce(() => { throw new Error('Read failed'); });
  saveChannels('me', {}, { work: plans });
  read.mockRestore();
  expect(loadChannels('me')).toEqual({ crew: lounge });
});

it('changes only the groups touched by this tab, including when a saved channel disappears', () => {
  saveChannels('me', {}, { crew: lounge });
  const first = loadChannels('me');
  saveChannels('me', first, { ...first, work: plans });
  saveChannels('me', first, { crew: plans });
  expect(loadChannels('me')).toEqual({ crew: plans, work: plans });
  saveChannels('me', first, {});
  expect(loadChannels('me')).toEqual({ crew: plans, work: plans });
  saveChannels('me', { crew: plans }, {});
  expect(loadChannels('me')).toEqual({ work: plans });
  expect(loadChannels('other')).toEqual({});
});
