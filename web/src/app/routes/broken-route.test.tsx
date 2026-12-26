import { render, screen } from '@testing-library/react';
import { press } from '@/testing/press';
import { createMemoryRouter, Outlet, RouterProvider } from 'react-router-dom';
import { BrokenRoute } from './broken-route';

function Broken(): never { throw new Error('This page is broken.'); }

it('replaces a page that fails, keeps what is around it, and leads home', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  const router = createMemoryRouter([{
    path: '/', element: <><p>Call panel</p><Outlet /></>,
    children: [{ errorElement: <BrokenRoute />, children: [
      { index: true, element: <h1>Home</h1> },
      { path: 'friends', element: <Broken /> },
    ] }],
  }], { initialEntries: ['/friends'] });
  render(<RouterProvider router={router} />);
  expect(await screen.findByRole('heading', { name: 'Something went wrong' })).toBeVisible();
  expect(screen.getByText('Call panel')).toBeVisible();
  expect(screen.queryByText(/broken\.$/u)).toBeNull();
  press(screen.getByRole('link', { name: 'Go to Home' }));
  expect(await screen.findByRole('heading', { name: 'Home' })).toBeVisible();
});
