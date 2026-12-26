import { inBar, type Entry } from './use-scene';

const entry = (name: string, offer: Entry['offer']['kind'] = 'none', screen?: 'live') => ({
  person: { identity: name, name, screen }, offer: { kind: offer }, note: undefined, own: undefined,
}) as unknown as Entry;
const names = ({ shown, more }: ReturnType<typeof inBar>) => [...shown.map(({ person }) => person.name), ...(more ? ['+' + more] : [])];

describe('people in the bar', () => {
  const people = [entry('jamie'), entry('mara', 'watch', 'live'), entry('dan'), entry('priya')];

  it('starts with those who share a screen', () => {
    expect(names(inBar(people, 400))).toEqual(['mara', 'jamie', 'dan', 'priya']);
  });

  it('counts those who have no room', () => {
    // Watch needs 108 and everyone else 44.
    expect(names(inBar(people, 240))).toEqual(['mara', 'jamie', 'dan', 'priya']);
    expect(names(inBar(people, 239))).toEqual(['mara', 'jamie', '+2']);
  });

  it('never leaves out everybody', () => {
    expect(names(inBar(people, 0))).toEqual(['mara', '+3']);
  });
});
