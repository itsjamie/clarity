import { createRef } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';

import { applyKitStyles } from '@/testing/kit-styles';

import { Avatar } from './avatar';
import { Badge } from './badge';
import { Banner } from './banner';
import { Button } from './button';
import { EmptyState } from './empty-state';
import { PaneHeader } from './pane-header';
import { Skeleton, Spinner } from './spinner';
import { StatusIcon } from './status-icon';
import { StatusPill } from './status-pill';

describe('Avatar', () => {
  it.each([
    ['Mara', 'M'],
    ['mara van dijk', 'MV'],
    ['  Dan  ', 'D'],
    ['CLR-7K2M-9QXA', '7K'],
    ['😀 Sam', 'S'],
    ['', '?'],
  ])('draws %j as %s', (name, initials) => {
    render(<Avatar name={name} />);
    expect(screen.getByText(initials)).toBeVisible();
  });

  it('reads out presence but not the initials, because the name stands beside it', () => {
    const { container, rerender } = render(<button><Avatar name="Mara" presence="online" /></button>);
    expect(screen.getByRole('button')).toHaveAccessibleName('Online');
    rerender(<button><Avatar name="Mara" presence="offline" speaking /></button>);
    expect(screen.getByRole('button')).toHaveAccessibleName('Offline');
    expect(container.querySelector('[data-speaking]')).not.toBeNull();
    rerender(<button><Avatar name="Mara" /></button>);
    expect(screen.getByRole('button')).toHaveAccessibleName('');
  });

  it('leaves presence to the words beside it when it is quiet', () => {
    const { container } = render(<button><Avatar name="Mara" presence="online" quiet /></button>);
    expect(container.querySelector('[data-presence="online"]')).not.toBeNull();
    expect(screen.getByRole('button')).toHaveAccessibleName('');
  });
});

describe('Badge', () => {
  it.each([
    [{ count: 3 }, '3', '3 unread'],
    [{ count: 99 }, '99', '99 unread'],
    [{ count: 100 }, '99+', '99+ unread'],
    [{ count: 1, kind: 'mention' }, '1', '1 mention'],
    [{ count: 4, kind: 'mention' }, '4', '4 mentions'],
    [{ count: 100, kind: 'mention' }, '99+', '99+ mentions'],
    [{ count: 1, kind: 'direct' }, '1', '1 unread'],
    [{ count: 1, kind: 'request' }, '1', '1 request'],
    [{ count: 2, kind: 'request' }, '2', '2 requests'],
    [{ count: 5, kind: 'waiting' }, '5', '5 waiting'],
    [{ count: 7, kind: 'dot' }, undefined, 'Unread'],
  ] as const)('with %j shows %s and says "%s"', (props, shown, said) => {
    const { container } = render(<button><Badge {...props} /></button>);
    expect(container.querySelector('[aria-hidden]')?.textContent).toBe(shown);
    expect(screen.getByRole('button')).toHaveAccessibleName(said);
  });

  it('is red for what is meant for you, and light for the rest', () => {
    const { container } = render(<>
      {(['mention', 'direct', 'request', 'waiting', 'unread'] as const).map(kind => <Badge key={kind} count={1} kind={kind} />)}
    </>);
    expect(container.querySelectorAll('.ui-badge--mention')).toHaveLength(4);
    expect(container.querySelectorAll('.ui-badge--unread')).toHaveLength(1);
  });

  it('shows nothing for zero', () => {
    const { container } = render(<Badge count={0} />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe('Banner', () => {
  it('interrupts a screen reader only for an error', () => {
    const { rerender } = render(<Banner tone="warning">Your microphone is not working.</Banner>);
    const warning = screen.getByRole('status');
    expect(warning).toHaveTextContent('Your microphone is not working.');
    rerender(<Banner tone="error" action={<Button size="sm">Try again</Button>}>Can’t reach the server.</Banner>);
    expect(screen.getByRole('alert')).toHaveTextContent('Can’t reach the server.');
    expect(warning).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Try again' })).toBeVisible();
  });
});

describe('EmptyState', () => {
  it('shows a spinner in place of the icon while something is on its way', () => {
    const { container, rerender } = render(<EmptyState icon="monitor" title="Connecting…" busy />);
    expect(container.querySelector('.ui-spinner')).not.toBeNull();
    expect(container.querySelector('.ui-icon')).toBeNull();
    rerender(<EmptyState icon="monitor" title="Connecting…" />);
    expect(container.querySelector('.ui-spinner')).toBeNull();
    expect(container.querySelector('.ui-icon')).not.toBeNull();
  });

  it('says what is missing and offers what fixes it', () => {
    render(
      <EmptyState icon="people" title="No friends yet" level={3} actions={<Button>Add a friend</Button>}>
        Add someone with their friend code.
      </EmptyState>,
    );
    expect(screen.getByRole('heading', { name: 'No friends yet', level: 3 })).toBeVisible();
    expect(screen.getByText('Add someone with their friend code.')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Add a friend' })).toBeVisible();
  });
});

describe('PaneHeader', () => {
  it('is headed by where you are, and can take focus when the pane changes', () => {
    const title = createRef<HTMLHeadingElement>();
    render(<PaneHeader title="general" icon="hash" meta="3 here" titleRef={title}><Button>Members</Button></PaneHeader>);
    const heading = screen.getByRole('heading', { name: 'general', level: 1 });
    title.current!.focus();
    expect(heading).toHaveFocus();
    expect(screen.getByText('3 here')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Back' })).toBeNull();
  });

  it('goes back on a phone, and shows a refresh without hiding anything', () => {
    const back = vi.fn();
    render(<PaneHeader title="Members" level={2} onBack={back} busy />);
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(back).toHaveBeenCalledOnce();
    expect(screen.getByRole('status')).toHaveTextContent('Loading');
    expect(screen.getByRole('heading', { name: 'Members', level: 2 })).toBeVisible();
  });

  it('shortens its words when there is little room, and never its status', () => {
    applyKitStyles();
    render(
      <PaneHeader title="Your room" status={<StatusPill tone="live">LIVE</StatusPill>} meta="3 here" busy />,
    );
    const items = [...screen.getByRole('heading').parentElement!.children];
    const shrinking = items.filter((item) => getComputedStyle(item).flexShrink !== '0');
    expect(items.map((item) => item.textContent)).toEqual(['Your room', 'LIVE', '3 here', 'Loading']);
    expect(shrinking.map((item) => item.textContent)).toEqual(['Your room', '3 here']);
    for (const item of shrinking) {
      expect(item).toHaveStyle({ minWidth: '0', overflow: 'hidden', textOverflow: 'ellipsis' });
    }
  });

  it('leaves no gap for a status that shows nothing', () => {
    applyKitStyles();
    render(<PaneHeader title="general" status={<Badge count={0} />} meta="Weekend crew" />);
    expect(screen.getByRole('heading').nextElementSibling).toHaveStyle({ display: 'none' });
  });
});

describe('Spinner and Skeleton', () => {
  it('say what is happening, unless words beside them do', () => {
    const { rerender } = render(<Spinner label="Connecting" />);
    expect(screen.getByRole('status')).toHaveTextContent('Connecting');
    rerender(<Spinner />);
    expect(screen.queryByRole('status')).toBeNull();
    rerender(<Skeleton rows={4} label="Loading messages" />);
    expect(screen.getByRole('status')).toHaveTextContent('Loading messages');
  });
});

describe('StatusIcon and StatusPill', () => {
  it('say in words what the icon or color says', () => {
    render(<><StatusIcon icon="mic-off" label="Muted" tone="warning" /><StatusPill tone="live">LIVE</StatusPill></>);
    expect(screen.getByText('Muted')).toBeVisible();
    expect(screen.getByText('LIVE')).toBeVisible();
  });

  it.each([[0, ''], [12, '12'], [240, '99+']])('shows %i of something as "%s", which only the label says out loud', (count, shown) => {
    render(<button><StatusIcon icon="bell-off" label="Muted, some unread" count={count} /></button>);
    const button = screen.getByRole('button');
    expect(button).toHaveAccessibleName('Muted, some unread');
    expect(button).toHaveTextContent(new RegExp('^' + shown.replace('+', '\\+') + 'Muted, some unread$', 'u'));
  });
});
