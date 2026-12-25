import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/group-response-validator.js';
import type { GroupCommand, GroupRequest, GroupResponse, PresenceServerMessage } from '@/generated/protocol';
import { ASK, deviceLinkTransition, REDEEM, type DeviceLink, type DeviceLinkEvent } from './device-link-machine';
import { hello, type Signer } from './hello';

type Ended = Extract<DeviceLink, { kind: 'linked' | 'failed' }>;

/** As long as the connection for the groups waits for an answer. */
const TIMEOUT_MS = 15_000;

/** Redeems the code of another device for this one. It never rejects. It acts
 * for no account, because the server links the device that signed. */
export function redeemDeviceLink(signer: Signer, command: Extract<GroupCommand, { type: 'redeemDeviceLink' }>): Promise<Ended> {
  return new Promise(resolve => {
    const url = groupsUrl();
    const socket = new WebSocket(url);
    let state: DeviceLink = { kind: 'challenge' };
    let timer = window.setTimeout(stop, TIMEOUT_MS);

    function stop() { advance({ kind: 'stop' }); }
    function advance(event: DeviceLinkEvent) {
      const next = deviceLinkTransition(state, event);
      if (next === state) return;
      state = next;
      window.clearTimeout(timer);
      if (next.kind === 'linked' || next.kind === 'failed') {
        socket.onclose = socket.onerror = socket.onmessage = null;
        socket.close();
        return resolve(next);
      }
      timer = window.setTimeout(stop, TIMEOUT_MS);
      if (next.kind === 'asking') request(ASK, { type: 'list' });
      if (next.kind === 'redeeming') request(REDEEM, command);
    }
    function request(requestId: number, sent: GroupCommand) {
      socket.send(JSON.stringify({ requestId, command: sent } satisfies GroupRequest));
    }

    async function receive(data: unknown) {
      if (typeof data !== 'string') return stop();
      const frame: unknown = JSON.parse(data);
      if (state.kind === 'asking' || state.kind === 'redeeming') {
        return validate(frame) ? advance({ kind: 'response', response: frame as GroupResponse }) : stop();
      }
      const auth = frame as PresenceServerMessage;
      if (auth.protocolVersion !== PROTOCOL_VERSION) return stop();
      if (state.kind === 'challenge' && auth.type === 'presence:challenge' && typeof auth.nonce === 'string') {
        advance({ kind: 'challenge' });
        const answer = await hello(signer, url, auth.nonce);
        advance({ kind: 'signed' });
        // The socket may have closed while this browser signed.
        if (socket.readyState === WebSocket.OPEN) socket.send(answer);
      } else if (state.kind === 'authenticating' && auth.type === 'presence:ready' && auth.code === signer.code) {
        advance({ kind: 'authenticated' });
      } else stop();
    }
    socket.onclose = socket.onerror = stop;
    socket.onmessage = event => { void receive(event.data).catch(stop); };
  });
}
