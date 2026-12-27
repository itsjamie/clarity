import { fireEvent, render, screen, within } from '@testing-library/react';

import type { PeerSnapshot } from '@/generated/protocol';
import { stubWindow } from '@/testing/window';

import { JoinRequests } from './join-requests';

const person = (name: string): PeerSnapshot => ({
  peerId: name, displayName: name, role: 'viewer', viewerState: 'pending', connected: true,
  joinedAt: '2026-01-01T00:00:00Z', friendCode: null,
});

function page(people: (string | PeerSnapshot)[], more: { full?: boolean; connected?: boolean; answered?: string[] } = {}) {
  return (
    <JoinRequests
      people={people.map(entry => typeof entry === 'string' ? person(entry) : entry)}
      full={more.full ?? false}
      connected={more.connected ?? true}
      answered={new Set(more.answered)}
      onLetIn={vi.fn()}
      onDecline={vi.fn()}
      onChangeLimit={vi.fn()}
    />
  );
}

const rows = () => within(screen.getByRole('region', { name: 'Join requests' })).queryAllByRole('listitem');
const letIn = (name: string) => screen.getByRole('button', { name: `Let in ${name}` });

describe('people who want to join', () => {
  beforeEach(() => stubWindow({ width: 1280 }));
  afterEach(() => vi.unstubAllGlobals());

  it('gives each person a row, up to three', () => {
    render(page(['June', 'Max', 'Ada']));
    expect(rows()).toHaveLength(3);
    expect(within(rows()[0]!).getAllByRole('button').map((button) => button.textContent)).toEqual(['Decline', 'Let in']);
    expect(screen.queryByText(/are waiting/u)).toBeNull();
  });

  it('distinguishes people with the same name on both admission controls', () => {
    const known = { ...person('June'), peerId: 'known', friendCode: 'clr-ABCD-EFGH' };
    render(page(['June', known]));
    const [guest, member] = rows();
    expect(within(guest!).getByText(/Unverified/)).toBeVisible();
    for (const action of ['Decline June', 'Let in June']) {
      expect(within(guest!).getByRole('button', { name: action })).toHaveAccessibleDescription(/Unverified.*any name/);
      expect(within(member!).getByRole('button', { name: action })).toHaveAccessibleDescription('Friend code clr-ABCD-EFGH');
    }
  });

  it('puts more than three into one line, with a list on request', () => {
    render(page(['June', 'Max', 'Ada', 'Kim']));
    expect(screen.getByText('4 people want to join')).toBeInTheDocument();
    expect(rows()).toHaveLength(0);
    fireEvent.click(screen.getByRole('button', { name: 'Show list' }));
    expect(rows()).toHaveLength(4);
  });

  it('lets nobody in while the room is full, and says what helps', () => {
    render(page(['June'], { full: true }));
    expect(letIn('June')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Decline June' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Change limit' })).toBeEnabled();
  });

  it('takes no answer the server would not hear', () => {
    render(page(['June'], { connected: false }));
    expect(letIn('June')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Decline June' })).toBeDisabled();
  });

  it('goes on with the next person after an answer', () => {
    const { rerender } = render(page(['June', 'Max']));
    letIn('June').focus();
    rerender(page(['June', 'Max'], { answered: ['June'] }));
    rerender(page(['Max']));
    expect(letIn('Max')).toHaveFocus();
  });
});
