import { useMemo, useState, type ReactNode } from 'react';
import { loadAppSettings, saveAppSettings } from '@/lib/settings/app-settings';
import { GroupsContext, MembersBeside, QuickReactions } from './groups-context';
import { GroupsSession } from './groups-session';

/** Holds the one groups session of this tab. It sits above every route, so
 * nothing the user opens can end it. */
export function GroupsProvider({ children }: { children: ReactNode }) {
  const [session] = useState(() => new GroupsSession());
  const members = useState(true);
  const [quick, setQuick] = useState(() => loadAppSettings().quickReactions);
  const reactions = useMemo(() => [quick, (chosen: string[]) => {
    setQuick(chosen);
    try {
      saveAppSettings({ quickReactions: chosen });
    } catch {
      // Without storage the choice counts until the tab closes.
    }
  }] as const, [quick]);
  return (
    <GroupsContext.Provider value={session}>
      <MembersBeside.Provider value={members}>
        <QuickReactions.Provider value={reactions}>{children}</QuickReactions.Provider>
      </MembersBeside.Provider>
    </GroupsContext.Provider>
  );
}
