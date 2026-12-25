import { render, screen } from '@testing-library/react';

import { Button } from './button';
import { Select } from './field';
import { SettingsGroup, SettingsRow } from './settings-group';
import { Switch } from './switch';

describe('SettingsGroup', () => {
  it('groups its settings under a heading', () => {
    render(
      <SettingsGroup title="Voice" description="Used in every call.">
        <Switch checked onChange={() => {}} label="Noise suppression" />
      </SettingsGroup>,
    );
    const group = screen.getByRole('group', { name: 'Voice' });
    expect(group).toHaveAccessibleDescription('Used in every call.');
    expect(group).toContainElement(screen.getByRole('switch', { name: 'Noise suppression' }));
    expect(screen.getByRole('heading', { name: 'Voice' })).toBeVisible();
  });
});

describe('SettingsRow', () => {
  it('names a control that has no words of its own', () => {
    render(
      <SettingsRow title="Microphone" description="Your system’s default is used.">
        {(control) => <Select {...control}><option>Default</option></Select>}
      </SettingsRow>,
    );
    expect(screen.getByRole('combobox', { name: 'Microphone' }))
      .toHaveAccessibleDescription('Your system’s default is used.');
  });

  it('leaves the name of a button alone', () => {
    render(<SettingsRow title="This device"><Button>Rename</Button></SettingsRow>);
    expect(screen.getByRole('button', { name: 'Rename' })).toBeVisible();
  });
});
