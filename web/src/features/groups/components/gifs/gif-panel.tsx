import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type MouseEvent } from 'react';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { PickerPanel, type PickerHandle, type PickerPlace } from '@/components/ui/picker';
import type { View } from '@/components/ui/picker-cells';
import { ignoreSecondPress } from '@/components/ui/second-press';
import type { Gif } from '@/generated/protocol';
import { useInFront } from '@/hooks/use-in-front';
import { savesData, touchFirst } from '@/hooks/use-media';
import { whenSlow } from '@/hooks/when-slow';
import { gifLabel, type GifLink } from './gif-link';
import { GifPicture } from './gif-picture';
import { searchWords } from './gif-search-machine';
import { layTiles, movingTiles } from './gif-tiles';
import { useCalm } from './use-calm';
import { useGif } from './use-gif';
import { useGifSearch } from './use-gif-search';

const HEAD = 32;
const NOTE = 96;
/** Keeps the tiles away from the scrollbar, or from the edge where there is none. */
const ASIDE = 8;
/** A pointer on its way across a tile does not load it. */
const REST_MS = 120;
/** The tiles that move change after this many pixels of scrolling, and not after each one. */
const STEP = 40;
/** The shapes of tiles that wait. */
const blank = [[4, 3], [1, 1], [3, 4], [5, 3], [1, 1], [4, 3]].map(([width = 1, height = 1]) => ({ width, height }));

interface GifPanelProps {
  place: PickerPlace;
  pass: string;
  onPick: (gif: GifLink) => void;
}

/** Searches for GIFs through the group's own server. A press on one picks it. */
export function GifPanel({ place, pass, onPick }: GifPanelProps) {
  const panel = useRef<PickerHandle>(null);
  const [text, setText] = useState('');
  const [search, tell] = useGifSearch(pass);
  const [view, setView] = useState<View>({ top: 0, width: 320, height: 300 });
  const [pointed, point] = useState<number>();
  const [rested, rest] = useState<number>();
  const front = useInFront();
  const calm = useCalm();
  const { kind, words, gifs } = search;
  const waits = kind === 'typing' || kind === 'loading';
  const { cells, height } = useMemo(() => layTiles(waits ? [...gifs, ...blank] : gifs, view.width - ASIDE, words ? 0 : HEAD), [gifs, waits, view.width, words]);

  useEffect(() => {
    const timer = window.setTimeout(() => rest(pointed), REST_MS);
    return () => window.clearTimeout(timer);
  }, [pointed]);
  const moving = front ? movingTiles(gifs, cells, view, { pointed: pointed === rested ? pointed : undefined, calm }) : undefined;

  const ending = view.top + 3 * view.height > height;
  useEffect(() => { if (kind === 'more' && ending) tell({ kind }); }, [kind, ending, tell]);

  const pick = ({ name, title, width, height }: Gif, press: Parameters<typeof ignoreSecondPress>[0]) => {
    ignoreSecondPress(press);
    panel.current!.close();
    onPick({ name, title, size: { width, height } });
  };
  const note = kind === 'busy' ? 'Too many searches. Wait a moment.'
    : kind === 'failed' ? 'GIFs can’t be loaded right now.'
      : kind === 'end' && gifs.length === 0 && (words ? <>No GIFs for “<bdi>{words}</bdi>”.</> : 'There are no GIFs right now.');
  return (
    <PickerPanel {...place} ref={panel} label="GIFs" foot="From GifSnap, through your server" onPoint={point}
      cells={cells.slice(0, gifs.length)} height={height + (note ? NOTE : 0)}
      onView={next => setView({ ...next, top: Math.round(next.top / STEP) * STEP })}
      search={{
        label: 'Search GIFs', text,
        onChange: text => {
          setText(text);
          tell({ kind: 'typed', words: searchWords(text) });
        },
        // Everyone gets what goes out, so this only leads to the first one. A phone needs the room of its keyboard.
        onEnter: event => {
          if (kind === 'typing') tell({ kind: 'search' });
          if (touchFirst()) panel.current!.focus();
          else if (gifs.length) {
            ignoreSecondPress(event);
            panel.current!.focus(0);
          }
        },
      }}>
      {cell => <>
        {!words && <h3 className="gif-panel__head">Trending</h3>}
        {gifs.map((gif, index) => {
          const props = cell(index);
          return props && <Tile key={gif.name} {...props} gif={gif} pass={pass} moves={!!moving?.has(index)} onPick={event => pick(gif, event)} />;
        })}
        {cells.slice(gifs.length).map((style, index) => <span key={index} className="gif-tile gif-tile--blank" style={style} />)}
        <div className="gif-panel__note" role="status" style={{ top: height, minHeight: note ? NOTE : 0 }}>
          {note ? <p>{note}</p> : words && gifs.length > 0 && <p className="sr-only">GIFs for {words}</p>}
          {kind === 'failed' && <Button size="sm" onClick={() => {
            // The button goes away, and the keys still work from here.
            panel.current!.focus();
            tell({ kind: 'again' });
          }}>Try again</Button>}
        </div>
      </>}
    </PickerPanel>
  );
}

interface TileProps extends Omit<ComponentProps<'button'>, 'onClick'> {
  gif: Gif;
  pass: string;
  moves: boolean;
  onPick: (event: MouseEvent) => void;
}

/** One GIF to pick, as its small picture where it has one. */
function Tile({ gif: { name, title, still }, pass, moves, onPick, ...props }: TileProps) {
  const saving = savesData();
  // Someone may only scroll past it.
  const [near, come] = useState(false);
  useLayoutEffect(() => whenSlow(() => come(true)), []);
  const want = !near ? 'nothing' : moves ? 'motion' : still || !saving ? 'picture' : 'nothing';
  const [state, tell] = useGif(name, { want, pass, stands: still ? 'still' : 'gif', saving });
  const failed = state.kind === 'failed';
  // Nobody can choose what they cannot see.
  return <button type="button" {...props} className="gif-tile" aria-label={gifLabel(title) + (failed ? ', can’t be loaded. Try again' : '')}
    onClick={failed ? () => tell({ kind: 'again' }) : onPick}>
    <GifPicture name={name} state={state} tell={tell} />
    {(failed || (near && state.kind === 'resting')) && <Icon name={failed ? 'refresh' : 'gif'} size={20} />}
  </button>;
}
