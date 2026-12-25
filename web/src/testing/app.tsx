import { act, render, screen } from '@testing-library/react';
import { createBrowserRouter, RouterProvider } from 'react-router-dom';
import { routes } from '@/app/router';
import type { GroupSnapshot } from '@/generated/protocol';
import { GroupsSocket } from './groups-server';
import { press } from './press';

/** The whole app at one address, on the history of the browser. The router
 * leads elsewhere without a click. */
export function openApp(path = '/groups') {
  window.history.replaceState(null, '', path);
  const router = createBrowserRouter(routes);
  onTestFinished(() => router.dispose());
  return { router, ...render(<RouterProvider router={router} />) };
}

/** The app at an address, with these groups confirmed. The test answers
 * everything after that. */
export async function openAt(path: string, ...groups: GroupSnapshot[]) {
  const app = openApp(path);
  const socket = GroupsSocket.last;
  await socket.signIn();
  socket.roster(...groups);
  return { ...app, socket };
}

export const openGroups = (...groups: GroupSnapshot[]) => openAt('/groups', ...groups);

/** Lets the control that sent a command hear how it ended. */
export const settled = () => act(async () => { await Promise.resolve(); });

/** Does something that moves through the history of the browser, and waits for
 * the browser to get there. On its own it presses Back. */
export const travel = (by: () => void = () => window.history.back()) => act(async () => {
  const arrived = new Promise(resolve => { window.addEventListener('popstate', resolve, { once: true }); });
  by();
  await arrived;
});

/** The message with this text. */
export const article = (body: string) => screen.getByText(body).closest<HTMLElement>('[role="article"]')!;

/** Opens a menu and presses one of its items. */
export function pick(item: string, trigger: HTMLElement) {
  press(trigger);
  press(screen.getByRole('menuitem', { name: item }));
}
