import { fireEvent, render, screen } from '@testing-library/react';

import { hasIcon } from '@/testing/icon';
import { stubWindow } from '@/testing/window';

import type { Capture } from '../session/capture-machine';
import { PresenterSession } from '../session/presenter-session';
import { SharingControls, StopSharing } from './presenter-bar';

const live = (hasAudio: boolean): Capture => ({
  kind: 'live',
  stream: {} as MediaStream,
  settings: { contentHint: 'text', hasAudio, requested: { mode: 'text', resolution: '1440p' } },
  sourceChange: null,
});

function show(capture: Capture, more: { audioRequested?: boolean; captureMode?: 'motion' } = {}) {
  const session = new PresenterSession('room', 'secret', 'http://localhost/r/room');
  const state = { ...session.getSnapshot(), audioRequested: true, ...more, capture };
  render(
    <>
      <SharingControls session={session} state={state} />
      <StopSharing session={session} capture={capture} />
    </>,
  );
}

const names = () => screen.getAllByRole('button').map((button) => button.textContent);

describe('the controls under the shared screen', () => {
  beforeEach(() => stubWindow({ width: 1400 }));
  afterEach(() => vi.unstubAllGlobals());

  it('offers only what has an effect right now', () => {
    show({ kind: 'idle' });
    expect(names()).toEqual(['Sound', 'Quality']);
  });

  it('offers every control while the screen is shared', () => {
    show(live(true));
    expect(names()).toEqual(['Pause', 'Change source', 'Pointers', 'Sound', 'Quality', 'Stop sharing']);
  });

  it('keeps words in a narrow bar where they fit', () => {
    stubWindow({ width: 390 });
    show({ kind: 'paused', by: 'you' });
    expect(names()).toEqual(['Sound', 'Quality', 'Stop sharing']);
  });

  it('keeps the word for stopping when the others are only icons', () => {
    stubWindow({ width: 390 });
    show(live(true));
    expect(names().filter(Boolean)).toEqual(['Stop sharing']);
    expect(screen.getByRole('button', { name: 'Pause' })).toBeInTheDocument();
  });

  it.each<[string, Capture, boolean, 'speaker' | 'speaker-off', string]>([
    ['are nothing before you share', { kind: 'idle' }, true, 'speaker-off', 'Turn on sound in the browser as well when you pick a source.'],
    ['are the sound of what you share', live(true), true, 'speaker', 'The others hear what you share.'],
    ['are nothing once the switch is off', live(true), false, 'speaker-off', 'The others hear nothing of what you share.'],
    ['are nothing from a source without sound', live(false), true, 'speaker-off', 'Shared without sound. Change the source, and turn on sound in the browser as well.'],
    ['are nothing in a pause', { kind: 'paused', by: 'you' }, true, 'speaker-off', 'Turn on sound in the browser as well when you pick a source.'],
  ])('shows what the others hear now, when they %s', (_, capture, audioRequested, icon, words) => {
    show(capture, { audioRequested });
    const button = screen.getByRole('button', { name: 'Sound' });
    expect(hasIcon(button, icon)).toBe(true);
    expect(button).toHaveAccessibleDescription(words);
    fireEvent.click(button);
    const share = screen.getByRole('switch', { name: 'Share sound' });
    expect(share).toHaveAccessibleDescription(words);
    if (audioRequested) expect(share).toBeChecked();
    else expect(share).not.toBeChecked();
  });

  it('says that a new quality waits for the next source', () => {
    show(live(true), { captureMode: 'motion' });
    fireEvent.click(screen.getByRole('button', { name: 'Quality' }));
    expect(screen.getByText('Takes full effect when you change the source.')).toBeInTheDocument();
  });
});
