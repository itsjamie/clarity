import { useState } from 'react';
import { loadAppSettings, saveAppSettings, type AppSettings } from '@/lib/settings/app-settings';

/** The settings of this browser. A change is saved at once. */
export function useAppSettings() {
  const [settings, setSettings] = useState<AppSettings>(loadAppSettings);
  const update = (patch: Partial<AppSettings>) => setSettings(saveAppSettings(patch));
  return [settings, update] as const;
}
