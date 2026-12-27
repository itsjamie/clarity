import { useCallback, useRef, type ReactNode, type UIEvent } from 'react';
import { useLocation } from 'react-router-dom';
import { Icon } from '@/components/ui/icon';
import { Keys } from '@/components/ui/keys';
import { ariaKeys } from '@/components/ui/shortcut';
import { CallView } from '@/features/groups/components/call/call-view';
import { GroupsNeeded } from '@/features/groups/components/groups-needed';
import { CallPanel } from '@/features/groups/components/sidebar/call-panel';
import { GroupSettingsSidebar } from '@/features/groups/components/sidebar/group-settings-sidebar';
import { GroupSidebar } from '@/features/groups/components/sidebar/group-sidebar';
import { entryOf, useGroups } from '@/features/groups/session/groups-context';
import { addsFirstGroup } from '@/features/groups/session/place-machine';
import { SettingsSidebar } from '@/features/settings/components/settings-sidebar';
import { useBack, useBackTrail } from '@/hooks/use-back';
import { useKeptFocus } from '@/hooks/use-kept-focus';
import { usePhone } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';
import { levelOf } from '../lib/level';
import { shortcutKeys } from '../lib/shortcut-keys';
import { HomeSidebar } from './home-sidebar';
import { Rail } from './rail';
import { ShellNotices } from './shell-notices';
import { TabBar } from './tab-bar';
import { YouCard } from './you-card';

interface FrameProps { onSearch: () => void; onAddFriend: () => void }

/** What stays around every page of the app: the way to every place, the call,
 * and who you are. The call view is part of it, because a call and the screens
 * popped out of it outlive the page. A phone shows one level at a time, and the
 * rail only beside the channels of a group. In a browser that can't keep an
 * identity only settings come here, and there is no other place to go to. */
export function ShellFrame({ children, ...open }: FrameProps & { children: ReactNode }) {
  const location = useLocation();
  const { pathname } = location;
  const { unavailable, place, roster, go, atCall: callSelected } = useGroups();
  const phone = usePhone();
  const main = useRef<HTMLElement>(null);
  const guest = useSessionState(identityStore).status === 'unsupported';
  useKeptFocus();
  useBackTrail();
  const level = levelOf(pathname, entryOf(location.state), unavailable || addsFirstGroup(place, roster));
  const listOnly = phone && level === 'list';
  const contentOnly = phone && level === 'content';
  const atCall = pathname === '/groups' && callSelected && !listOnly;
  const back = useBack(() => go(place, { list: true, replace: true }));
  const notices = <div className="shell__notices"><ShellNotices /></div>;
  return (
    <div className="shell" data-level={level} data-guest={guest || undefined}>
      {!phone && <button type="button" className="shell__skip" onClick={() => main.current?.focus()}>Skip to content</button>}
      {phone && notices}
      {!guest && (!phone || (listOnly && pathname === '/groups')) && <Rail />}
      <div className="shell__side">
        {!phone && <SearchButton onSearch={open.onSearch} />}
        {(!phone || listOnly) && <List {...open} />}
        {!(phone && atCall) && <CallPanel quiet={atCall} />}
        {!phone && !guest && <YouCard />}
      </div>
      {!phone && notices}
      <main className="shell__main" ref={main} tabIndex={-1} hidden={listOnly}>
        {children}
        <CallView shown={atCall} onBack={phone ? back : undefined} />
      </main>
      {phone && !contentOnly && !guest && <TabBar />}
    </div>
  );
}

/** Search stays in reach even when a long channel list has scrolled. */
function SearchButton({ onSearch }: { onSearch: () => void }) {
  const keys = shortcutKeys('palette')!;
  return (
    <button type="button" className="shell__search" aria-haspopup="dialog" aria-keyshortcuts={ariaKeys(keys)} onClick={onSearch}>
      <Icon name="search" size={16} /> Search <Keys shortcut={keys} />
    </button>
  );
}

/** The list beside the page. Each one keeps its own place while it scrolls. */
function List(open: FrameProps) {
  const { pathname } = useLocation();
  const { known, unavailable, place, group } = useGroups();
  const phone = usePhone();
  const settings = pathname.startsWith('/settings');
  const shown = pathname === '/groups' && group && !group.direct ? group : undefined;
  const key = settings ? 'settings' : shown ? shown.id + (place.kind === 'group-settings' ? '/settings' : '') : 'home';
  const scroll = useKeptScroll(key);
  return (
    <div className="shell__list" {...scroll}>
      {phone && pathname === '/groups' && <SearchButton onSearch={open.onSearch} />}
      {settings ? <SettingsSidebar />
        : shown ? place.kind === 'group-settings' ? <GroupSettingsSidebar group={shown} /> : <GroupSidebar group={shown} />
        : pathname === '/groups' && !unavailable && (phone || !known) ? <nav className="sidebar" aria-label="Groups"><GroupsNeeded rows={8} /></nav>
        : <HomeSidebar onAddFriend={open.onAddFriend} />}
    </div>
  );
}

// A phone drops the list whenever it shows a page, so this outlives it.
const kept = new Map<string, number>();

function useKeptScroll(key: string) {
  const ref = useCallback((node: HTMLDivElement | null) => { if (node) node.scrollTop = kept.get(key) ?? 0; }, [key]);
  return { ref, onScroll: (event: UIEvent<HTMLElement>) => { kept.set(key, event.currentTarget.scrollTop); } };
}
