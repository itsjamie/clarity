import { useRef, useState } from 'react';
import { IconButton } from '@/components/ui/button';
import { Picker, PickerPanel, type PickerHandle, type PickerPlace } from '@/components/ui/picker';
import { ignoreSecondPress } from '@/components/ui/second-press';
import { emojiName, fiveReactions } from '@/lib/emoji/emoji-list';
import { tooManyReactions } from '../../session/errors';
import { EmojiPanel } from './emoji-panel';
import type { Reacting } from './reactions';
import { useTabStop } from './tab-stop';

/** Opens everything there is to react with. */
export function AddReaction({ reacting, ...beside }: { reacting: Reacting } & Pick<PickerPlace, 'side' | 'align'>) {
  const tabIndex = useTabStop();
  return <Picker trigger={props => <IconButton {...props} icon="add-reaction" label={reacting.full ? tooManyReactions : 'Add reaction'} size="sm" tabIndex={tabIndex} disabled={reacting.full} />}>
    {place => <ReactionPanel place={{ ...place, ...beside }} reacting={reacting} />}
  </Picker>;
}

export function ReactionPanel({ place, reacting }: { place: PickerPlace; reacting: Reacting }) {
  const { few, full, shown, toggle } = reacting;
  const mine = (emoji: string) => shown.some(reaction => reaction.mine && reaction.emoji === emoji);
  if (few) return <FiveReactions place={place} mine={mine} onPick={toggle} />;
  return <EmojiPanel place={place} onPick={toggle} reacting={{ mine, takes: emoji => !full || shown.some(reaction => reaction.emoji === emoji) }} />;
}

const five = Object.values(fiveReactions);
const HIGH = 48, EDGE = 8;

/** For a server that knows only these. */
function FiveReactions({ place, mine, onPick }: { place: PickerPlace; mine: (emoji: string) => boolean; onPick: (emoji: string) => void }) {
  const panel = useRef<PickerHandle>(null);
  const [width, setWidth] = useState(320);
  const wide = width / five.length;
  return <PickerPanel {...place} ref={panel} label="Reactions" height={HIGH + 2 * EDGE} onView={view => setWidth(view.width)}
    cells={five.map((_, index) => ({ left: index * wide, top: EDGE, width: wide, height: HIGH }))}>
    {cell => five.map((emoji, index) => <button key={emoji} type="button" {...cell(index)} className="emoji-panel__cell" aria-label={emojiName(emoji)} aria-pressed={mine(emoji)}
      onClick={event => {
        ignoreSecondPress(event);
        panel.current!.close();
        onPick(emoji);
      }}>{emoji}</button>)}
  </PickerPanel>;
}
