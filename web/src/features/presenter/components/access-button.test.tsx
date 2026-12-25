import { fireEvent, render, screen } from '@testing-library/react';

import type { RoomAccessPolicy } from '@/generated/protocol';
import { hasIcon } from '@/testing/icon';
import { stubWindow } from '@/testing/window';

import { AccessButton } from './access-button';

describe('who can watch, in the header of your room', () => {
  afterEach(() => vi.unstubAllGlobals());

  it.each<[RoomAccessPolicy, 'link' | 'shield' | 'lock', string]>([
    ['public', 'link', 'Anyone with the link'],
    ['approvalRequired', 'shield', 'You let people in'],
    ['friendsOnly', 'lock', 'Friends only'],
  ])('has an icon and words for %s, and only the icon in a small window', (policy, icon, words) => {
    const onOpen = vi.fn();
    stubWindow({ width: 1280 });
    const { unmount } = render(<AccessButton policy={policy} onOpen={onOpen} />);
    const wide = screen.getByRole('button', { name: `Access: ${words}` });
    expect(wide).toHaveTextContent(words);
    expect(hasIcon(wide, icon)).toBe(true);
    fireEvent.click(wide);
    expect(onOpen).toHaveBeenCalledOnce();
    unmount();

    stubWindow({ width: 640 });
    render(<AccessButton policy={policy} onOpen={onOpen} />);
    const small = screen.getByRole('button', { name: `Access: ${words}` });
    expect(small).toHaveTextContent('');
    expect(hasIcon(small, icon)).toBe(true);
  });
});
