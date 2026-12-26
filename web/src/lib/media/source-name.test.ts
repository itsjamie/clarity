import { sharedSource } from './source-name';

describe('shared source name', () => {
  it.each([
    ['monitor', 'Entire screen', 'Sharing your entire screen'],
    ['window', 'Window', 'Sharing a window'],
    ['browser', 'Browser tab', 'Sharing a browser tab'],
  ])('says what kind of source a %s is, whatever its label', (surface, name, sharing) => {
    for (const label of ['screen:0:0', 'window:1234:0', 'web-contents-media-stream://12:34', 'Budget 2026', '']) {
      expect(sharedSource(surface, label)).toEqual({ name, sharing });
    }
  });

  it.each([
    'screen:0:0',
    'window:1234:0',
    'web-contents-media-stream://12:34',
    '{4f1c2c9e-7a51-4d0b-9d46-0a1b2c3d4e5f}',
    '4f1c2c9e-7a51-4d0b-9d46-0a1b2c3d4e5f',
    'kZq8Q2x1f7m0Yw3v5r9T+/hJkLmNoPq=',
    '   ',
    '',
  ])('never shows the internal label %j', (label) => {
    expect(sharedSource(undefined, label)).toEqual({ name: 'Screen', sharing: 'Sharing your screen' });
  });

  it.each(['Screen 1', 'Primary Monitor', 'Budget 2026: draft', 'notes.txt', 'Zoë’s slides'])(
    'uses the human name %j when the browser reports no surface',
    (label) => {
      expect(sharedSource(undefined, ` ${label} `)).toEqual({ name: label, sharing: `Sharing ${label}` });
    },
  );

  it('uses the label for a surface it does not know', () => {
    expect(sharedSource('application', 'Figma').name).toBe('Figma');
  });
});
