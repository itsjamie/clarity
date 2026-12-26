import type { RouteObject } from 'react-router-dom';

import { BrokenRoute } from './routes/broken-route';
import { FriendsRoute } from './routes/friends-route';
import { GroupsRoute } from './routes/groups-route';
import { HomeRoute } from './routes/home-route';
import { JoinRoute } from './routes/join-route';
import { LandingRoute } from './routes/landing-route';
import { LinkRoute } from './routes/link-route';
import { OnboardingRoute } from './routes/onboarding-route';
import { PresenterRoute } from './routes/presenter-route';
import { RootRoute } from './routes/root-route';
import { SettingsRoute } from './routes/settings-route';
import { ShellRoute } from './routes/shell-route';
import { ViewerRoute } from './routes/viewer-route';

// Add new browser paths to spa_fallback in crates/clarity-server/src/app.rs too.
export const routes: RouteObject[] = [
  {
    element: <RootRoute />,
    errorElement: <main className="first-run"><BrokenRoute /></main>,
    children: [
      {
        path: '/',
        element: <ShellRoute />,
        children: [{
          errorElement: <BrokenRoute />,
          children: [
            { index: true, element: <HomeRoute /> },
            { path: 'friends', element: <FriendsRoute /> },
            { path: 'groups', element: <GroupsRoute /> },
            { path: 'settings/:section?', element: <SettingsRoute /> },
          ],
        }],
      },
      { path: '/join', element: <JoinRoute /> },
      { path: '/link', element: <LinkRoute /> },
      { path: '/onboarding', element: <OnboardingRoute /> },
      { path: '/welcome', element: <LandingRoute /> },
      { path: '/present/:roomId', element: <PresenterRoute /> },
      { path: '/r/:roomId', element: <ViewerRoute /> },
    ],
  },
];
