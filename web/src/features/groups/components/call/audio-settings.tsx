import { Switch } from '@/components/ui/switch';
import { VoiceChoices } from '@/features/voice/components/voice-choices';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';

const paths = {
  direct: 'Connected directly to your server. ', relay: 'Connected through your server’s relay. ',
  mixed: 'Connected directly and through your server’s relay. ', unknown: '', interrupted: '',
} as const;

/** A connection to LiveKit says nothing about where the media goes. */
export function VoicePrivacy({ path, routing }: { path?: VoiceSnapshot['path']; routing?: VoiceSnapshot['routing'] }) {
  if (!path) return <p className="quiet">Calls start peer to peer. The server can forward media when upload is limited or someone chooses it.</p>;
  if (!routing) return <p className="quiet">{paths[path]}The server forwards audio and video.</p>;
  const { peer, server, limited, legacy } = routing;
  const route = peer && server ? 'Some streams use the server, others go peer to peer.'
    : peer ? 'Media goes peer to peer.' : server ? 'The server forwards media.' : 'No media is flowing.';
  return <p className="quiet" role="status">{path === 'interrupted' ? 'Connection interrupted.' : route}
    {(path === 'relay' || path === 'mixed') && <> {paths[path].trim()}</>}
    {limited && ' The server is helping with limited upload.'}
    {legacy && routing.preference === 'automatic' && ' Turn on server forwarding to include people using older apps.'}
    {!!server && ' The operator can access forwarded media.'}</p>;
}

/** The choices for calls, during one. A test borrows the microphone, and the call
 * gets it back as it was. */
export function AudioSettings({ engine, snapshot }: { engine: VoiceEngine; snapshot: VoiceSnapshot }) {
  return <>
    <VoiceChoices engine={engine} snapshot={snapshot} />
    {snapshot.routing && <Switch label="Use the server for this call" checked={snapshot.routing.preference === 'server'}
      onChange={enabled => engine.useServer(enabled)}
      description="Off uses peer-to-peer media first. The server can help when several people strain your upload." />}
    <VoicePrivacy path={snapshot.path} routing={snapshot.routing} />
  </>;
}
