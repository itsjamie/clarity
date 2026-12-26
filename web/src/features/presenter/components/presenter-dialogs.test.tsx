import { render, screen } from '@testing-library/react';

import { PresenterSession } from '../session/presenter-session';
import { PresenterDialogs } from './presenter-dialogs';

it.each([
  [true, 60_000, 'Sharing stops. The room stays open for 60 seconds, so you can come back.'],
  [false, 300_000, 'The room stays open for 5 minutes, so you can come back.'],
])('says before you leave how long the server keeps the room (sharing: %s)', (sharing, stays, words) => {
  const session = new PresenterSession('room', 'secret', 'http://localhost/r/room');
  vi.spyOn(session, 'staysWithoutYou').mockReturnValue(stays);
  render(
    <PresenterDialogs
      open="leave" session={session} snapshot={null} viewerLimit={{ kind: 'settled' }} connected sharing={sharing}
      onDone={vi.fn()} onLeave={vi.fn()}
    />,
  );
  expect(screen.getByRole('dialog', { name: 'Leave your room?' })).toHaveAccessibleDescription(words);
});
