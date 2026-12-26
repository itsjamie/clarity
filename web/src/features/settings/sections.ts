import type { IconName } from '@/components/ui/icon';
import type { IdentityStatus } from '@/lib/identity/identity-machine';

/** App settings, as the sidebar lists them. The ids are in the address. The
 * desktop uses the same names for the same things. */
export const settingsGroups = [
  { title: 'You', sections: [
    { id: 'profile', title: 'Profile', icon: 'person' },
    { id: 'privacy', title: 'Privacy', icon: 'lock' },
    { id: 'devices', title: 'Linked devices', icon: 'device' },
    { id: 'recovery', title: 'Account recovery', icon: 'key' },
  ] },
  { title: 'Calls and sharing', sections: [
    { id: 'voice', title: 'Voice and audio', icon: 'mic' },
    { id: 'sharing', title: 'Screen sharing', icon: 'share-screen' },
  ] },
  { title: 'This device', sections: [
    { id: 'appearance', title: 'Appearance', icon: 'image' },
    { id: 'notifications', title: 'Notifications', icon: 'bell' },
    { id: 'server', title: 'Server and network', icon: 'server' },
  ] },
] as const satisfies readonly { title: string; sections: readonly { id: string; title: string; icon: IconName }[] }[];

export const settingsSections = settingsGroups.flatMap<(typeof settingsGroups)[number]['sections'][number]>(group => group.sections);

export type SettingsSection = (typeof settingsSections)[number]['id'];

const forRooms = { title: 'Rooms', sections: settingsSections.filter(({ id }) => id === 'sharing' || id === 'server') };

/** What there is to set. A browser that can't keep an identity still has rooms, and nothing else. */
export function settingsFor(identity: IdentityStatus): readonly { title: string; sections: readonly (typeof settingsSections)[number][] }[] {
  return identity === 'unsupported' ? [forRooms] : settingsGroups;
}

/** Sections that became a part of another one. Links to them still work. */
const former: Record<string, SettingsSection> = { video: 'sharing', about: 'server' };

export function settingsSection(id: string | undefined): SettingsSection | undefined {
  if (id !== undefined && Object.hasOwn(former, id)) return former[id];
  return settingsSections.find(section => section.id === id)?.id;
}

const anchors: Record<string, SettingsSection> = {
  '#profile': 'profile', '#notifications': 'notifications', '#sharing': 'sharing', '#privacy': 'privacy',
  '#blocks': 'privacy', '#network': 'server', '#devices': 'devices', '#recovery': 'recovery', '#server-setup': 'server',
};

/** Settings used to be one page. Its links still lead to the right section. */
export function sectionOfAnchor(hash: string): SettingsSection | undefined {
  return Object.hasOwn(anchors, hash) ? anchors[hash] : undefined;
}

let last: SettingsSection | undefined;
/** The section to open again, while the app runs. */
export const lastSection = () => last;
export const rememberSection = (section: SettingsSection) => { last = section; };
