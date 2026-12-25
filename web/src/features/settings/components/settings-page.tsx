import type { ComponentType } from 'react';
import { Page } from '@/components/layout/page';
import { useEscape } from '@/hooks/use-escape';
import { settingsSections, type SettingsSection } from '../sections';
import { AppearanceSection } from './appearance-section';
import { DevicesSection } from './devices-section';
import { NotificationsSection } from './notifications-section';
import { PrivacySection } from './privacy-section';
import { ProfileSection } from './profile-section';
import { RecoverySection } from './recovery-section';
import { ServerSection } from './server-section';
import { SharingSection } from './sharing-section';
import { VoiceSection } from './voice-section';

const content: Record<SettingsSection, ComponentType> = {
  profile: ProfileSection, privacy: PrivacySection, devices: DevicesSection, recovery: RecoverySection,
  voice: VoiceSection, sharing: SharingSection, appearance: AppearanceSection, notifications: NotificationsSection, server: ServerSection,
};

/** One section of the app settings. Give it the section as its key. */
export function SettingsPage({ section, onBack }: { section: SettingsSection; onBack: () => void }) {
  useEscape(onBack);
  const Content = content[section];
  const { title, icon } = settingsSections.find(item => item.id === section)!;
  return <Page title={title} context="Settings" icon={icon} onBack={onBack}><Content /></Page>;
}
