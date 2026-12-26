/** Between tiles, and between pictures. */
export const GAP = 8;
/** Around tiles. A picture goes all the way to the edge. */
export const EDGE = 12;

export interface Size { width: number; height: number }
export interface Box extends Size { left: number; top: number }

/** What a tile holds: a name, a line below it, "LIVE", "Watch", or a line with
 * "Bring back" and "Stop watching". */
export type Load = 'name' | 'note' | 'live' | 'offer' | 'window';

/** Equal tiles in rows, in the middle of their box. They scroll when it is too low. */
export interface Tiles extends Size {
  box: Box;
  /** Tall has the name below a large avatar. Slim is one line. All look the same. */
  form: 'tall' | 'slim';
  columns: number;
  /** One row that goes on beyond the box, and scrolls sideways. */
  line?: true;
  /** The side of an avatar. */
  face: number;
}

/** Your own screen, with the words beside or below it, and the room for its picture. */
export interface OwnCard extends Box { form: 'lying' | 'standing'; picture: Size }

export interface StagePlan {
  /** The pictures you watch, in the order they were given. */
  screens: Box[];
  /** Your own screen, while there is no other to watch. */
  own?: OwnCard;
  /** Left out when the pictures need all of the stage. Everyone then stands in the bar below it. */
  people?: Tiles;
}

interface Scene {
  /** The shapes of the pictures, as width through height. */
  ratios: number[];
  /** You share a screen. It takes the place of your own tile. */
  own: boolean;
  /** What the tile of each person holds. */
  people: Load[];
  /** Who has room in the bar below. There is no such bar on a phone. */
  bar: 'all' | 'some' | 'none';
}

const least: Record<Tiles['form'], Record<Load, Size>> = {
  tall: {
    name: { width: 124, height: 96 }, note: { width: 124, height: 112 }, live: { width: 124, height: 96 },
    offer: { width: 132, height: 128 }, window: { width: 156, height: 146 },
  },
  slim: {
    name: { width: 136, height: 44 }, note: { width: 136, height: 44 }, live: { width: 176, height: 44 },
    offer: { width: 208, height: 44 }, window: { width: 252, height: 44 },
  },
};

/** What a tall tile needs besides its avatar. */
const besides: Record<Load, number> = { name: 54, note: 70, live: 54, offer: 96, window: 114 };

/** So many people, and what each of their tiles needs so that all look the same. */
interface Crowd { count: number; tall: Size; slim: Size; besides: number }

function crowdOf(people: Load[]): Crowd {
  const loads: Load[] = ['name', ...people];
  const all = (form: Tiles['form']) => ({
    width: Math.max(...loads.map(load => least[form][load].width)), height: Math.max(...loads.map(load => least[form][load].height)),
  });
  return { count: people.length, tall: all('tall'), slim: all('slim'), besides: Math.max(...loads.map(load => besides[load])) };
}

/**
 * Where everything goes on the stage of a call. Pictures come first: whatever
 * else there is gets only room that would not make them larger, or not by much
 * when the bar cannot take everyone. Without a picture, people fill the stage, up
 * to a size that shows nothing more.
 */
export function planStage(stage: Size, { ratios, own, people, bar }: Scene): StagePlan {
  const crowd = crowdOf(people);
  if (ratios.length === 0) return withoutPictures(stage, own, crowd);
  const best = pictures(stage, ratios);
  const { boxes, used } = best;
  const below = { left: EDGE, top: used.height + GAP, width: stage.width - 2 * EDGE, height: stage.height - used.height - 2 * GAP };
  const beside = { left: used.width + EDGE, top: EDGE, width: stage.width - used.width - 2 * EDGE, height: stage.height - 2 * EDGE };
  const phone = bar === 'none';
  // They stay small next to a picture. On a phone nothing else needs the room below it.
  const high = Math.min(200, Math.max(phone ? 180 : 140, 0.42 * below.height));
  const wide = Math.min(280, Math.max(200, 0.36 * beside.width));
  const [tiles] = [
    fitted(below, crowd, { width: phone ? below.width : 1.42 * high, height: high }), fitted(beside, crowd, { width: wide, height: 0.7 * wide }),
  ].filter(tiles => tiles !== undefined).sort((a, b) => Number(a.form === 'slim') - Number(b.form === 'slim') || b.width - a.width);
  if (tiles) {
    const { box } = tiles;
    if (box === below && phone) return { screens: boxes, people: snug(tiles, crowd) };
    // Pictures and people stand together in the middle.
    const spare = { width: box === beside ? box.width - widthOf(tiles) : stage.width - used.width,
      height: box === below ? box.height - heightOf(tiles, crowd) : stage.height - used.height };
    const by = { left: Math.floor(spare.width / 2), top: Math.floor(spare.height / 2) };
    return { screens: moved(boxes, by), people: snug({ ...tiles, box: box === below
      ? { ...box, top: box.top + by.top, height: heightOf(tiles, crowd) } : { ...box, left: box.left + by.left, width: widthOf(tiles) } }, crowd) };
  }
  const alone = { screens: centered(best, stage) };
  if (bar === 'all') return alone;
  /** So many lines of people below pictures that make room for them. */
  const under = (rows: number) => {
    const height = rows * (crowd.slim.height + GAP) - GAP;
    const rest = pictures({ width: stage.width, height: Math.max(1, stage.height - height - 2 * GAP) }, ratios);
    return { screens: centered(rest, { width: stage.width, height: rest.used.height }), box: { ...below, top: rest.used.height + GAP, height } };
  };
  const all = under(Math.ceil(crowd.count / Math.max(1, Math.floor((below.width + GAP) / (crowd.slim.width + GAP)))));
  if (all.screens[0]!.width >= 0.88 * boxes[0]!.width) return { screens: all.screens, people: snug(slim(all.box, crowd), crowd) };
  // Too many for that. They scroll, where two rows and the edge of a third have room.
  const { width, height } = crowd.slim;
  const rows = [beside, below].find(box => box.width >= width && box.height >= 2 * (height + GAP) + 10);
  if (rows) return { screens: boxes, people: snug(slim(rows, crowd), crowd) };
  if (bar === 'some') return alone;
  // The part of a tile at the end says that there are more. Next to nothing, or almost all of it, would not.
  const { screens, box } = under(1);
  const most = (box.width + GAP) / (width + GAP);
  const shown = Math.max(1.3, ...[0.3, 0.7].map(part => Math.floor(most - part) + part));
  return { screens, people: { box, form: 'slim', columns: crowd.count, line: true, width: Math.floor((box.width + GAP) / shown) - GAP, height, face: 28 } };
}

function withoutPictures(stage: Size, own: boolean, crowd: Crowd): StagePlan {
  const inside = { left: EDGE, top: EDGE, width: Math.max(0, stage.width - 2 * EDGE), height: Math.max(0, stage.height - 2 * EDGE) };
  // Larger ones show nothing more, and two of them stay beside each other.
  const most = { width: Math.min(560, Math.max(400, inside.width / 2)), height: 400 };
  if (!own) return { screens: [], people: snug(fitted(inside, crowd, most) ?? slim(inside, crowd), crowd) };
  const card = ownCard(inside);
  // People stay between the sides of the card, and two of them are as wide as it is.
  const box = { left: card.left, width: card.width, top: card.top + card.height + GAP, height: Math.max(0, inside.height - card.height - GAP) };
  if (card.form === 'lying') most.width = (card.width - GAP) / 2;
  const tiles = fitted(box, crowd, most) ?? slim(box, crowd);
  // Both together in the middle.
  const shift = Math.max(0, Math.floor((box.height - heightOf(tiles, crowd)) / 2));
  return {
    screens: [],
    own: { ...card, top: card.top + shift },
    people: snug({ ...tiles, box: { ...box, top: box.top + shift, height: box.height - 2 * shift } }, crowd),
  };
}

const moved = (boxes: Box[], by: { left: number; top: number }) => boxes.map(box => ({ ...box, left: box.left + by.left, top: box.top + by.top }));

const centered = ({ boxes, used }: ReturnType<typeof pictures>, room: Size) =>
  moved(boxes, { left: Math.floor((room.width - used.width) / 2), top: Math.floor((room.height - used.height) / 2) });

/** As wide as its rows, so that none takes one more. When the rows are too many
 * they scroll, and the bar for that needs some of the width. */
function snug(tiles: Tiles, crowd: Crowd): Tiles {
  const { box, columns } = tiles;
  if (heightOf(tiles, crowd) > box.height) return { ...tiles, width: Math.max(1, Math.min(tiles.width, Math.floor((box.width - 12 + GAP) / columns) - GAP)) };
  const width = widthOf(tiles);
  return { ...tiles, box: { ...box, left: box.left + Math.floor((box.width - width) / 2), width } };
}

/** Your own screen lies on top of the others in the call. */
function ownCard(inside: Box): OwnCard {
  const width = Math.floor(Math.min(inside.width, Math.max(960, 0.6 * inside.width)));
  const lying = width >= 500;
  const most = Math.max(1, lying ? width / 2 - EDGE : width - 2 * EDGE);
  const picture = { width: Math.floor(most), height: Math.floor(Math.min(most * 9 / 16, Math.max(128, 0.45 * inside.height - 2 * EDGE))) };
  return { form: lying ? 'lying' : 'standing', left: inside.left + Math.floor((inside.width - width) / 2), top: inside.top,
    width, height: picture.height + 2 * EDGE + (lying ? 0 : 126), picture };
}

export const placed = ({ left, top, width, height }: Box) => ({ left, top, width, height });

/** The largest size of this shape that fits. */
export function fit(ratio: number, room: Size): Size {
  const width = Math.min(room.width, room.height * ratio);
  return { width: Math.round(width), height: Math.round(width / ratio) };
}

/** Where these pictures go from the corner at zero, and the room they take. Side
 * by side they are equally high and below each other equally wide, whichever
 * shows more. For three or four also consider a grid, centering a lone last picture. */
export function pictures(room: Size, ratios: number[]): { boxes: Box[]; used: Size } {
  const gaps = GAP * (ratios.length - 1);
  const wide = ratios.reduce((sum, ratio) => sum + ratio, 0);
  const tall = ratios.reduce((sum, ratio) => sum + 1 / ratio, 0);
  const height = Math.max(1, Math.min(room.height, (room.width - gaps) / wide));
  const width = Math.max(1, Math.min(room.width, (room.height - gaps) / tall));
  const beside = 1.02 * height * height * wide >= width * width * tall;
  let left = 0;
  let top = 0;
  let boxes = ratios.map(ratio => {
    const box = beside ? { left, top, width: Math.floor(height * ratio), height: Math.floor(height) }
      : { left, top, width: Math.floor(width), height: Math.floor(width / ratio) };
    if (beside) left += box.width + GAP;
    else top += box.height + GAP;
    return box;
  });
  if (ratios.length > 2) {
    const cell = { width: Math.max(1, (room.width - GAP) / 2), height: Math.max(1, (room.height - GAP) / 2) };
    const grid = ratios.map((ratio, index) => {
      const column = index === 2 && ratios.length === 3 ? 0.5 : index % 2;
      const height = Math.min(cell.height, cell.width / ratio);
      return {
        left: Math.floor(column * (cell.width + GAP) + (cell.width - height * ratio) / 2),
        top: Math.floor(Math.floor(index / 2) * (cell.height + GAP) + (cell.height - height) / 2),
        width: Math.floor(height * ratio), height: Math.floor(height),
      };
    });
    const area = (screens: Box[]) => screens.reduce((sum, box) => sum + box.width * box.height, 0);
    if (area(grid) >= area(boxes)) {
      boxes = moved(grid, { left: -Math.min(...grid.map(box => box.left)), top: -Math.min(...grid.map(box => box.top)) });
    }
  }
  return { boxes, used: {
    width: Math.max(...boxes.map(box => box.left + box.width)),
    height: Math.max(...boxes.map(box => box.top + box.height)),
  } };
}

/** The largest tiles for so many people, or nothing when they do not fit. */
function fitted(box: Box, crowd: Crowd, most: Size): Tiles | undefined {
  if (box.width <= 0 || box.height <= 0) return undefined;
  const { columns, width, height } = grid(box, crowd.count, most);
  if (width >= crowd.tall.width && height >= crowd.tall.height) {
    return { box, form: 'tall', columns, width, height, face: Math.min(96, Math.max(32, Math.floor(height - crowd.besides))) };
  }
  const line = slim(box, crowd);
  return line.width >= crowd.slim.width && heightOf(line, crowd) <= box.height ? line : undefined;
}

/** One line for each person. Names have room, unless there would be too many
 * rows for that. Then as many lines as possible stand beside each other. */
function slim(box: Box, crowd: Crowd): Tiles {
  const { width: narrowest, height } = crowd.slim;
  const count = Math.max(1, crowd.count);
  const width = (columns: number) => Math.floor((box.width + GAP) / columns) - GAP;
  const tiles = (columns: number): Tiles =>
    ({ box, form: 'slim', columns, width: Math.max(1, Math.min(width(columns), columns === 1 ? 420 : narrowest + 124)), height, face: 28 });
  const roomy = tidiest(count, columns => width(columns) >= narrowest + 64 && heightOf(tiles(columns), crowd) <= box.height);
  return tiles(roomy ?? Math.min(count, Math.max(1, Math.floor((box.width + GAP) / (narrowest + GAP)))));
}

const widthOf = ({ columns, width }: Tiles) => columns * (width + GAP) - GAP;
const heightOf = ({ columns, height }: Tiles, { count }: Crowd) => Math.ceil(count / columns) * (height + GAP) - GAP;

/** Of the numbers of columns that will do, the one that looks tidiest: with few
 * rows, and few holes in the last one, which are worse than another row. */
function tidiest(count: number, does: (columns: number) => boolean) {
  const mess = (columns: number) => {
    const rows = Math.ceil(count / columns);
    return rows + 1.5 * (columns * rows - count);
  };
  return Array.from({ length: count }, (_, index) => count - index).filter(does)
    .reduce<number | undefined>((found, next) => found === undefined || mess(next) < mess(found) ? next : found, undefined);
}

/** The number of columns that makes tiles largest or about as large, and their size. */
export function grid(room: Size, people: number, most: Size): Size & { columns: number } {
  const count = Math.max(1, people);
  const part = (length: number, parts: number) => Math.max(0, (length - GAP * (parts - 1)) / parts);
  const size = (columns: number) =>
    Math.min(part(room.width, columns), 1.3 * part(room.height, Math.ceil(count / columns)), most.width);
  const best = Math.max(...Array.from({ length: count }, (_, index) => size(index + 1)));
  const columns = tidiest(count, columns => size(columns) >= 0.9 * best)!;
  // Tiles may be higher or wider than their usual shape to fill the stage, most of all when it is a tall one.
  const height = Math.min(part(room.height, Math.ceil(count / columns)), most.height, size(columns) / (room.height > room.width ? 0.87 : 1.1));
  // Below each other they are like the rows of a list, which are all as wide as it is.
  const wide = columns === 1 ? most.width : Math.min(most.width, 1.6 * height);
  return { columns, width: Math.floor(Math.min(part(room.width, columns), wide)), height: Math.floor(height) };
}
