import { useContext, useRef, useState, type RefObject } from 'react';
import { Button, IconButton } from '@/components/ui/button';
import { Menu, MenuItem, MenuRow, MenuSeparator } from '@/components/ui/menu';
import type { PickerPlace } from '@/components/ui/picker';
import { Tooltip } from '@/components/ui/tooltip';
import { emojiName, fiveReactions } from '@/lib/emoji/emoji-list';
import { tooManyReactions } from '../../session/errors';
import { QuickReactions } from '../../session/groups-context';
import { AddReaction, ReactionPanel } from './add-reaction';
import type { Reacting } from './reactions';
import { useTabStop } from './tab-stop';

interface MessageToolsProps {
  /** The message on screen. A right click or a long press there opens the menu. */
  over: RefObject<HTMLElement | null>;
  /** Missing when there are no words to copy. */
  onCopy?: () => void;
  /** Copies what makes a GIF in another message. */
  onCopyLink?: () => void;
  /** Leads from the result of a search to its place in the conversation. */
  onShow?: () => void;
  /** Missing in an archive, where nothing changes anymore. */
  reacting?: Reacting;
  onReply?: () => void;
  onEdit?: () => void;
  onDelete?: () => void;
}

/** What someone can do with a message. It shows while the pointer or the
 * keyboard is on that message. The menu has all of it, because a long press
 * opens nothing else. */
export function MessageTools({ over, onCopy, onCopyLink, onShow, reacting, onReply, onEdit, onDelete }: MessageToolsProps) {
  const row = useRef<HTMLDivElement>(null);
  const tabIndex = useTabStop();
  /** Where the menu was that asked for every emoji. */
  const [place, setPlace] = useState<PickerPlace>();
  const quick = useQuickReactions(reacting);
  const openPanel = () => {
    const anchor = over.current!;
    const menu = row.current!.closest('[role="menu"]')!.getBoundingClientRect();
    const box = anchor.getBoundingClientRect();
    setPlace({
      id: anchor.dataset.message + '-reactions', anchor, point: { x: menu.left - box.left, y: menu.top - box.top },
      origin: document.activeElement as HTMLElement, onClose: () => setPlace(undefined),
    });
  };
  return (
    <div className="message__side">
      <div className="message__tools" role="group" aria-label="Message actions">
        {onShow && <Tooltip label="Show in conversation" whenCut>
          <Button className="message__show" variant="ghost" size="sm" icon="chat" tabIndex={tabIndex} onClick={onShow}>Show in conversation</Button>
        </Tooltip>}
        {/* The results of a search already have a long button here. */}
        {!onShow && quick.map(({ emoji, name, mine, off, press }) => <Tooltip key={emoji} label={name}>
          <button type="button" tabIndex={tabIndex} className="message__quick" aria-label={name} aria-pressed={mine} aria-disabled={off || undefined} onClick={press}>{emoji}</button>
        </Tooltip>)}
        {reacting && <AddReaction reacting={reacting} />}
        {onReply && <IconButton icon="reply" label="Reply" size="sm" tabIndex={tabIndex} onClick={onReply} />}
        {(onReply || onCopy || onCopyLink || onShow) && <Menu align="end" contextFor={over} trigger={props => <IconButton {...props} icon="more" label="More actions" size="sm" tabIndex={tabIndex} />}>
          {reacting && <>
            <MenuRow ref={row} label="Reactions">
              {quick.map(({ emoji, name, mine, off, press }) => <MenuItem key={emoji} label={name} checked={mine} disabled={off} onSelect={press}>{emoji}</MenuItem>)}
              <MenuItem icon="add-reaction" label={reacting.full ? tooManyReactions : 'Add reaction'} disabled={reacting.full} onSelect={openPanel} />
            </MenuRow>
            <MenuSeparator />
          </>}
          {onShow && <MenuItem icon="chat" onSelect={onShow}>Show in conversation</MenuItem>}
          {onReply && <MenuItem icon="reply" onSelect={onReply}>Reply</MenuItem>}
          {onCopy && <MenuItem icon="copy" onSelect={onCopy}>Copy text</MenuItem>}
          {onCopyLink && <MenuItem icon="link" onSelect={onCopyLink}>Copy link</MenuItem>}
          {onEdit && <MenuItem icon="pencil" onSelect={onEdit}>Edit</MenuItem>}
          {onDelete && <>
            <MenuSeparator />
            <MenuItem danger icon="trash" onSelect={onDelete}>Delete</MenuItem>
          </>}
        </Menu>}
        {place && reacting && <ReactionPanel place={place} reacting={reacting} />}
      </div>
    </div>
  );
}

/** The emoji that take one press here, with what each press does. */
function useQuickReactions(reacting?: Reacting) {
  const [quick] = useContext(QuickReactions);
  if (!reacting) return [];
  const { few, full, shown, toggle } = reacting;
  const five: readonly string[] = Object.values(fiveReactions);
  return quick.filter(emoji => !few || five.includes(emoji)).map(emoji => {
    const there = shown.find(reaction => reaction.emoji === emoji);
    const off = full && !there;
    const name = emojiName(emoji) + (off ? '. ' + tooManyReactions : '');
    return { emoji, name, mine: !!there?.mine, off, press: () => { if (!off) toggle(emoji); } };
  });
}
