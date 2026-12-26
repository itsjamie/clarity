import { answer, code, holdsPage, late, looks, mirrorTransition } from './mirror-machine';

const looking = answer('one', undefined);

describe('mirrorTransition', () => {
  it('shows the picture once the page is not in it, and keeps it away otherwise', () => {
    expect(mirrorTransition(looking, { kind: 'found', at: 'one', mirror: false })).toEqual({ kind: 'clear', at: 'one' });
    expect(mirrorTransition(looking, { kind: 'found', at: 'one', mirror: true })).toEqual({ kind: 'mirror', at: 'one' });
  });

  it('looks again when the window moves to another display', () => {
    for (const mirror of [true, false]) {
      expect(mirrorTransition(answer('one', mirror), { kind: 'moved', at: 'two', known: undefined })).toEqual({ kind: 'looking', at: 'two' });
    }
    expect(mirrorTransition(looking, { kind: 'moved', at: 'two', known: undefined })).toEqual({ kind: 'looking', at: 'two' });
  });

  it('remembers the answer for a display', () => {
    expect(mirrorTransition(answer('two', false), { kind: 'moved', at: 'one', known: true })).toEqual({ kind: 'mirror', at: 'one' });
    expect(mirrorTransition(answer('two', true), { kind: 'moved', at: 'one', known: false })).toEqual({ kind: 'clear', at: 'one' });
  });

  it('changes nothing without a move, or for a search that is over', () => {
    const states = [looking, answer('one', true), answer('one', false)];
    for (const state of states) expect(mirrorTransition(state, { kind: 'moved', at: 'one', known: undefined })).toBe(state);
    for (const state of states) expect(mirrorTransition(state, { kind: 'found', at: 'two', mirror: true })).toBe(state);
    for (const state of states.slice(1)) expect(mirrorTransition(state, { kind: 'found', at: 'one', mirror: state.kind === 'clear' })).toBe(state);
  });
});

describe('holdsPage', () => {
  const points = 600;
  const total = code.length * looks + late;
  /** What was lit at each look, seen `delay` looks later. */
  const lit = (look: number, delay: number) => look < delay ? false : code[Math.floor((look - delay) / looks)] ?? false;
  const film = (light: (look: number, point: number) => number) =>
    Array.from({ length: total }, (_, look) => Uint8Array.from({ length: points }, (_, point) => light(look, point)));

  it.each([0, 1, 2, 3])('finds the page in a picture that is %i looks late', delay => {
    expect(holdsPage(film((look, point) => point >= 100 && point < 130 ? lit(look, delay) ? 28 : 0 : 90))).toBe(true);
  });

  it('finds it when capturing changed the light a little', () => {
    expect(holdsPage(film((look, point) => point < 8 ? lit(look, 1) ? 35 : 6 : 200))).toBe(true);
  });

  it('is not fooled by a dark, a bright or a moving picture', () => {
    expect(holdsPage(film(() => 0))).toBe(false);
    expect(holdsPage(film(() => 28))).toBe(false);
    expect(holdsPage(film(look => look % 2 ? 28 : 0))).toBe(false);
    expect(holdsPage(film(look => lit(look, 0) ? 230 : 0))).toBe(false);
    let seed = 7;
    const noise = () => (seed = seed * 48_271 % 2_147_483_647) % 256;
    expect(holdsPage(film(noise))).toBe(false);
  });

  it('needs more than a few points', () => {
    expect(holdsPage(film((look, point) => point < 4 && lit(look, 0) ? 28 : point < 4 ? 0 : 90))).toBe(false);
  });

  it('says no when there is no picture', () => {
    expect(holdsPage([])).toBe(false);
    expect(holdsPage(film(() => 0).slice(0, 3))).toBe(false);
  });
});
