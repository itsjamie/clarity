import { EDGE, fit, GAP, grid, pictures, planStage, type Box, type Load, type Size, type StagePlan } from './stage-layout';

const wide = 16 / 9;
/** The stage of a window that is 1280, 1920 or 390 wide, and 800, 1080 or 844 high. */
const desk = { width: 976, height: 683 };
const large = { width: 1616, height: 963 };
const phone = { width: 390, height: 728 };

type Scene = Omit<Parameters<typeof planStage>[1], 'people'> & { people: number; load: Load };

const plan = (stage: Size, { ratios = [], own = false, people = 3, load = 'name', bar = 'all' }: Partial<Scene> = {}) =>
  planStage(stage, { ratios, own, people: Array.from({ length: people }, () => load), bar });

function inside(stage: Size, box: Box) {
  expect(box.left).toBeGreaterThanOrEqual(0);
  expect(box.top).toBeGreaterThanOrEqual(0);
  expect(box.left + box.width).toBeLessThanOrEqual(stage.width);
  expect(box.top + box.height).toBeLessThanOrEqual(stage.height);
}

function apart(a: Box, b: Box) {
  expect(a.left + a.width <= b.left || b.left + b.width <= a.left || a.top + a.height <= b.top || b.top + b.height <= a.top).toBe(true);
}

describe('the stage of a call', () => {
  it('fits four undistorted streams and centers the third while a fourth is away', () => {
    const room = { width: 1288, height: 728 };
    expect(pictures(room, [wide, wide, wide, wide]).boxes[3]).toEqual({ left: 648, top: 368, width: 640, height: 360 });
    expect(pictures(room, [wide, wide, wide]).boxes[2]!.left).toBe(324);
    for (const stage of [room, desk, phone]) {
      for (const ratios of [[wide, wide, wide], [wide, wide, wide, wide], [0.4, 1, 2, 3]]) {
        const { boxes } = pictures(stage, ratios);
        expect(boxes).toHaveLength(ratios.length);
        boxes.forEach((box, i) => {
          inside(stage, box);
          expect(Math.abs(box.width / box.height - ratios[i]!)).toBeLessThan(0.05);
          for (const other of boxes.slice(0, i)) apart(box, other);
        });
      }
    }
  });
  it.each([
    ['one person is large, but no poster', desk, 1, { columns: 1, width: 476, height: 400 }],
    ['one person is no poster in a large window either', large, 1, { columns: 1, width: 560, height: 400 }],
    ['two stand beside each other', desk, 2, { columns: 2, width: 472, height: 400 }],
    ['three are two and one', desk, 3, { columns: 2, width: 472, height: 325 }],
    ['four make a square', desk, 4, { columns: 2, width: 472, height: 325 }],
    ['five are three and two', desk, 5, { columns: 3, width: 312, height: 283 }],
    ['nine make three rows', desk, 9, { columns: 3, width: 312, height: 214 }],
    ['three make one row in a large window', large, 3, { columns: 3, width: 525, height: 400 }],
    ['two stand below each other on a phone', phone, 2, { columns: 1, width: 366, height: 348 }],
    ['four do as well', phone, 4, { columns: 1, width: 366, height: 170 }],
    ['five stand in pairs on a phone', phone, 5, { columns: 2, width: 179, height: 205 }],
    ['six stand in pairs on a phone', phone, 6, { columns: 2, width: 179, height: 205 }],
  ] as const)('%s', (_, stage, people, size) => {
    const { people: tiles } = plan(stage, { people });
    expect(tiles).toMatchObject({ form: 'tall', ...size });
    expect(tiles!.face).toBeGreaterThanOrEqual(72);
  });

  it('gives pictures all of the stage, and people only what is left', () => {
    for (const stage of [desk, large, phone, { width: 636, height: 583 }, { width: 844, height: 260 }]) {
      for (const ratios of [[wide], [wide, 4 / 3], [9 / 16], [wide, 9 / 16], [21 / 9]]) {
        for (const people of [1, 3, 9, 25]) {
          const { screens, people: tiles } = plan(stage, { ratios, people });
          expect(screens.map(box => [box.width, box.height])).toEqual(pictures(stage, ratios).boxes.map(box => [box.width, box.height]));
          for (const [index, box] of screens.entries()) {
            inside(stage, box);
            expect(box.width / box.height).toBeCloseTo(ratios[index]!, 1);
            if (tiles) apart(box, tiles.box);
          }
          if (screens[1]) apart(screens[0]!, screens[1]);
          if (tiles) inside(stage, tiles.box);
        }
      }
    }
  });

  it('puts people below, beside or into the bar', () => {
    const where = ({ screens: [first], people }: StagePlan) => !people ? 'bar' : people.box.top > first!.top + first!.height ? 'below' : 'beside';
    expect(where(plan(desk, { ratios: [wide] }))).toBe('below');
    expect(where(plan(desk, { ratios: [wide, wide] }))).toBe('beside');
    expect(where(plan({ width: 1062, height: 583 }, { ratios: [wide] }))).toBe('bar');
    expect(where(plan({ width: 844, height: 260 }, { ratios: [wide] }))).toBe('beside');
    // On a phone the picture stands on top, as high as its shape needs.
    const small = plan(phone, { ratios: [wide], bar: 'none', people: 4 });
    expect(small.screens).toEqual([{ left: 0, top: 0, width: 390, height: 219 }]);
    expect(small.people).toMatchObject({ form: 'tall', columns: 2, width: 179, height: 200 });
  });

  it('keeps people close to the pictures, together in the middle', () => {
    // Two pictures side by side leave half of a large stage.
    const { screens, people } = plan(large, { ratios: [wide, 1.6], people: 5 });
    const bottom = Math.max(...screens.map(box => box.top + box.height));
    expect(people!.box.top - bottom).toBe(GAP);
    expect(people).toMatchObject({ form: 'tall', columns: 5 });
    expect(people!.height).toBeGreaterThanOrEqual(190);
    expect(Math.abs(screens[0]!.top - (large.height - people!.box.top - people!.height - GAP))).toBeLessThanOrEqual(1);
    // Beside a tall picture as well.
    const tall = plan(desk, { ratios: [9 / 16], people: 4 });
    expect(tall.people!.box.left - tall.screens[0]!.left - tall.screens[0]!.width).toBe(EDGE);
    expect(Math.abs(tall.screens[0]!.left - (desk.width - tall.people!.box.left - tall.people!.box.width - EDGE))).toBeLessThanOrEqual(1);
    // And at the edges when there is nothing to spare.
    expect(plan(desk, { ratios: [wide], people: 2 }).screens[0]).toMatchObject({ left: 0, top: 0 });
  });

  it('centers a picture that has the stage for itself', () => {
    const { screens, people } = plan({ width: 1136, height: 610 }, { ratios: [wide] });
    expect(people).toBeUndefined();
    expect(screens).toEqual([{ left: 26, top: 0, width: 1084, height: 610 }]);
  });

  it('makes a picture a little smaller rather than leaving someone out', () => {
    const { screens: [box], people } = plan(desk, { ratios: [wide], people: 9, load: 'offer', bar: 'some' });
    expect(people).toMatchObject({ form: 'slim', columns: 3 });
    expect(people!.line).toBeUndefined();
    expect(box!.width).toBeLessThan(976);
    expect(box!.width).toBeGreaterThan(0.88 * 976);
    expect(box!.left + box!.width / 2).toBeCloseTo(976 / 2, -1);
    inside(desk, people!.box);
    apart(box!, people!.box);
    // Not when it would lose more than that.
    const low = { width: 976, height: 583 };
    expect(plan(low, { ratios: [wide], people: 20, load: 'offer', bar: 'some' })).toEqual(plan(low, { ratios: [wide], people: 20, load: 'offer' }));
  });

  it('lets a crowd scroll in rows where a picture leaves room for them', () => {
    for (const [stage, ratios, bar] of [[{ width: 320, height: 524 }, [wide, wide], 'none'], [desk, [wide], 'some'], [desk, [wide, wide], 'some']] as const) {
      const { screens, people } = plan(stage, { ratios: [...ratios], people: 40, bar });
      expect(screens.map(box => box.width)).toEqual(pictures(stage, [...ratios]).boxes.map(box => box.width));
      expect(people!.line).toBeUndefined();
      expect(people!.box.height).toBeGreaterThan(100);
      expect(people!.columns * (people!.width + GAP) - GAP).toBeLessThanOrEqual(people!.box.width);
      inside(stage, people!.box);
    }
  });

  it('keeps one line for people where the bar has no room for them', () => {
    const { screens, people } = plan({ width: 390, height: 500 }, { ratios: [9 / 16], people: 12, bar: 'none' });
    expect(people).toMatchObject({ form: 'slim', columns: 12, height: 44, line: true });
    expect(people!.box.top + people!.height).toBeLessThanOrEqual(500);
    apart(screens[0]!, people!.box);
    // Part of the next tile shows at the end, so nobody takes these for everyone.
    const shown = (tiles: typeof people) => (tiles!.box.width + GAP) / (tiles!.width + GAP);
    expect(people!.width).toBeGreaterThanOrEqual(136);
    expect(shown(people)).toBeCloseTo(2.3, 1);
    // Beside the chat there is almost room for two that can be watched. The second one keeps its name.
    const narrow = plan({ width: 457, height: 583 }, { ratios: [wide, 1.28], people: 4, load: 'offer', bar: 'none' }).people;
    expect(narrow).toMatchObject({ form: 'slim', line: true });
    expect(narrow!.width).toBeGreaterThanOrEqual(208);
    expect(shown(narrow)).toBeCloseTo(1.7, 1);
  });

  it('shows two pictures beside or below each other, whichever is larger', () => {
    const [left, right] = pictures({ width: 1600, height: 500 }, [wide, wide]).boxes;
    expect(right!.left).toBe(left!.width + GAP);
    const [top, bottom] = pictures({ width: 600, height: 900 }, [wide, wide]).boxes;
    expect(bottom!.top).toBe(top!.height + GAP);
  });

  it('puts your own screen above the others, together in the middle', () => {
    const { own, people } = plan(large, { own: true, people: 2 });
    expect(own).toMatchObject({ form: 'lying', width: 960 });
    const top = own!.top;
    const bottom = large.height - people!.box.top - people!.box.height;
    expect(Math.abs(top - bottom)).toBeLessThanOrEqual(EDGE);
    apart(own!, people!.box);
    expect(plan(phone, { own: true, people: 2 }).own).toMatchObject({ form: 'standing', width: 366 });
  });

  it('keeps people between the sides of your own screen', () => {
    for (const stage of [desk, large, { width: 636, height: 583 }]) {
      const { own, people } = plan(stage, { own: true, people: 2 });
      expect(people!.box).toMatchObject({ left: own!.left, width: own!.width });
      expect(2 * people!.width + GAP).toBe(own!.width);
      expect(plan(stage, { own: true, people: 5 }).people!.box.width).toBeLessThanOrEqual(own!.width);
    }
  });

  it('leaves room for the words beside or below the picture of your own screen', () => {
    for (const stage of [desk, large, phone, { width: 636, height: 583 }, { width: 520, height: 260 }]) {
      const { form, width, height, picture } = plan(stage, { own: true }).own!;
      if (form === 'lying') expect(width - picture.width).toBeGreaterThanOrEqual(width / 2);
      else expect(height - picture.height).toBeGreaterThan(120);
      expect(picture.height).toBeLessThanOrEqual(height - 2 * EDGE);
    }
  });

  it('fits a shape into a room', () => {
    expect(fit(2, { width: 100, height: 100 })).toEqual({ width: 100, height: 50 });
    expect(fit(0.5, { width: 100, height: 100 })).toEqual({ width: 50, height: 100 });
  });

  it('gives the names in slim tiles room, and full rows', () => {
    // What is left below a picture of 976 by 549.
    const strip = (people: number, load: 'name' | 'offer') => plan(desk, { ratios: [wide], people, load }).people!;
    expect(strip(4, 'offer')).toMatchObject({ form: 'slim', columns: 2, width: 332 });
    expect(strip(3, 'offer')).toMatchObject({ form: 'slim', columns: 3, width: 312 });
    expect(strip(8, 'name')).toMatchObject({ form: 'slim', columns: 4, width: 232 });
    // A name beside "LIVE" needs more room, and one of those counts for all.
    const mixed = planStage({ width: 596, height: 524 }, { ratios: [wide, 1.6], own: false, people: ['live', 'name', 'name', 'name', 'name'], bar: 'none' }).people!;
    expect(mixed.form).toBe('slim');
    expect(mixed.width).toBeGreaterThanOrEqual(176);
    // More of them get less, before anyone has to scroll.
    expect(strip(12, 'name')).toMatchObject({ form: 'slim', columns: 6, width: 152 });
  });

  it('is as wide as its rows, so that none takes one more', () => {
    for (const people of [1, 2, 3, 5, 7, 9]) {
      for (const scene of [{}, { own: true }, { ratios: [wide] }, { ratios: [wide, 1.6] }]) {
        const { box, columns, width } = plan(desk, { ...scene, people }).people!;
        expect(box.width).toBe(columns * (width + GAP) - GAP);
      }
    }
    expect(plan(desk, { ratios: [1.6, 4 / 3] }).people).toMatchObject({ columns: 1 });
  });

  it('scrolls when there are too many people, and never needs more width than there is', () => {
    const crowd = plan({ width: 320, height: 300 }, { people: 40, load: 'offer' }).people!;
    expect(crowd).toMatchObject({ form: 'slim', columns: 1 });
    expect(crowd.width).toBeLessThanOrEqual(crowd.box.width);
  });

  it('stands in for a stage that has no size yet', () => {
    expect(plan({ width: 0, height: 0 }).people).toMatchObject({ form: 'slim', columns: 1 });
    expect(plan({ width: 0, height: 0 }, { ratios: [wide], own: true, bar: 'none' }).screens).toHaveLength(1);
  });

  it('prefers tidy rows to a slightly larger tile', () => {
    expect(grid({ width: 1200, height: 500 }, 8, { width: 480, height: 400 }).columns).toBe(4);
    expect(grid({ width: 1592, height: 939 }, 7, { width: 560, height: 400 }).columns).toBe(4);
  });
});
