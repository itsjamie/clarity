import { act, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { FirstRun } from '@/features/shell/components/first-run';
import { identityStore } from '@/lib/presence/presence-service';
import { settled } from '@/testing/app';
import { identity } from '@/testing/groups-server';
import { PHONE, setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';
import { OnboardingRoute } from './onboarding-route';

const button = (name: string) => screen.getByRole('button', { name });
const field = () => screen.getByLabelText('Your name');
const type = (value: string) => fireEvent.change(field(), { target: { value } });

describe('First run', () => {
  const create = vi.spyOn(identityStore, 'create');
  beforeEach(() => {
    vi.spyOn(identityStore, 'load').mockResolvedValue();
    create.mockReset().mockImplementation(async () => {
      await Promise.resolve();
      vi.spyOn(identityStore, 'getSnapshot').mockReturnValue(identity);
    });
    render(
      <MemoryRouter initialEntries={['/onboarding']}>
        <Routes>
          <Route path="/onboarding" element={<OnboardingRoute />} />
          <Route path="/" element={<h1>Home</h1>} />
          <Route path="/welcome" element={<h1>For guests</h1>} />
          <Route path="/link" element={<h1>Link this browser</h1>} />
        </Routes>
      </MemoryRouter>,
    );
  });
  afterEach(() => { vi.mocked(identityStore.getSnapshot).mockRestore?.(); });

  it('says who sees the name before asking for it', () => {
    expect(field()).toHaveFocus();
    expect(field()).toHaveAccessibleDescription('Friends and people in your groups and rooms see this name.');
  });

  it('is not needed to use rooms', () => {
    expect(screen.getByRole('link', { name: 'Continue as guest' })).toHaveAccessibleDescription('Use rooms without a profile.');
    press(screen.getByRole('link', { name: 'Continue as guest' }));
    expect(screen.getByRole('heading', { name: 'For guests' })).toBeVisible();
    expect(create).not.toHaveBeenCalled();
  });

  it('lets someone go on who is already on another device', () => {
    expect(screen.getByRole('link', { name: 'Link this browser' })).toHaveAccessibleDescription('Use your groups from another device.');
    press(screen.getByRole('link', { name: 'Link this browser' }));
    expect(screen.getByRole('heading', { name: 'Link this browser' })).toBeVisible();
    expect(create).not.toHaveBeenCalled();
  });

  // Groups show this name to everyone, so a placeholder would hide the code
  // that tells two unnamed people apart.
  it('asks for a name and never makes one up', async () => {
    expect(button('Continue')).toBeDisabled();
    type('  ');
    expect(button('Continue')).toBeDisabled();
    fireEvent.submit(field());
    expect(create).not.toHaveBeenCalled();
    type(' Mara K ');
    press(button('Continue'));
    expect(create).toHaveBeenCalledExactlyOnceWith('Mara K');
    await settled();
  });

  it('shows the friend code before Home', async () => {
    type('Mara');
    press(button('Continue'));
    await settled();
    expect(screen.getByRole('heading', { name: 'Welcome, Me' })).toHaveFocus();
    expect(screen.getByText('Send this code to a friend so they can add you.')).toBeVisible();
    expect(screen.getByText(identity.friendCode)).toBeVisible();
    expect(button('Copy friend code')).toBeEnabled();
    // Where it is from now on. A phone has no place for it beside your name.
    expect(screen.getByText('You can copy it again next to your name in the sidebar.')).toBeVisible();
    act(() => setMedia(PHONE));
    expect(screen.getByText('You can copy it again in Friends.')).toBeVisible();
    press(button('Go to Home'));
    expect(screen.getByRole('heading', { name: 'Home' })).toBeVisible();
  });

  it('keeps the name when the profile could not be created', async () => {
    create.mockRejectedValueOnce(new Error('QuotaExceededError'));
    type('Mara');
    press(button('Continue'));
    await settled();
    // What went wrong inside helps nobody. What to do about it does.
    expect(screen.getByRole('alert')).toHaveTextContent('This browser couldn’t save your profile. Leave private browsing, or use another browser.');
    expect(field()).toHaveValue('Mara');
    press(button('Continue'));
    expect(create).toHaveBeenCalledTimes(2);
    await settled();
  });

  it('leaves rooms to those whose browser can keep no profile', async () => {
    create.mockImplementation(async () => {
      await Promise.resolve();
      vi.spyOn(identityStore, 'getSnapshot').mockReturnValue({ ...identity, status: 'unsupported', friendCode: null, publicKeyBase64: null, createdAt: null });
      throw new Error('This browser cannot create an identity key.');
    });
    type('Mara');
    press(button('Continue'));
    await settled();
    expect(screen.getByText(/^This browser can’t keep a profile/)).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Continue' })).toBeNull();
    press(screen.getByRole('link', { name: 'Continue as guest' }));
    expect(screen.getByRole('heading', { name: 'For guests' })).toBeVisible();
  });
});

it('leaves the touch keyboard closed so guests and returning users can see their choices', () => {
  setMedia(PHONE, TOUCH);
  render(<MemoryRouter><FirstRun onDone={vi.fn()} /></MemoryRouter>);
  expect(field()).not.toHaveFocus();
  expect(screen.getByRole('navigation', { name: 'Other ways to continue' })).toBeVisible();
});

/** Linking a browser makes a profile without a name. If that fails, someone may
 * go on without the other device. */
it('asks a profile without a name for one, and keeps the profile', async () => {
  vi.spyOn(identityStore, 'load').mockResolvedValue();
  vi.spyOn(identityStore, 'getSnapshot').mockReturnValue({ ...identity, displayName: null });
  const create = vi.spyOn(identityStore, 'create').mockClear();
  const rename = vi.spyOn(identityStore, 'setDisplayName').mockImplementation(displayName => {
    vi.mocked(identityStore.getSnapshot).mockReturnValue({ ...identity, displayName });
  });
  const done = vi.fn();
  render(<MemoryRouter><FirstRun onDone={done} /></MemoryRouter>);
  type('Mara');
  press(button('Continue'));
  await settled();
  expect(rename).toHaveBeenCalledExactlyOnceWith('Mara');
  expect(create).not.toHaveBeenCalled();
  expect(screen.getByRole('heading', { name: 'Welcome, Mara' })).toBeVisible();
  expect(done).not.toHaveBeenCalled();
  vi.restoreAllMocks();
});

it('lets someone be who took their name back', () => {
  vi.spyOn(identityStore, 'load').mockResolvedValue();
  vi.spyOn(identityStore, 'getSnapshot').mockReturnValue({ ...identity, displayName: '' });
  const done = vi.fn();
  render(<MemoryRouter><FirstRun onDone={done} /></MemoryRouter>);
  expect(done).toHaveBeenCalled();
  vi.restoreAllMocks();
});
