# Private groups on desktop

Open **Private groups** below the Friends list. The desktop client uses
the saved device identity and the signaling server in Settings. Keep the
same public key when returning to a group. Changing the local key gives
you a different identity.

- To host, click **Copy public key**. Set the server's `GROUPS_CREATOR_KEY`
  to that value and configure persistent storage before creating a group.
  Only the configured key can create groups. Never share your private key.
- To join, paste a single-use invitation and select **Join**.
- Owners and moderators can open **Manage channels and invites** to create
  named text or voice channels, issue an invitation or revoke one.
  **Copy invite** copies a bearer token that expires after one hour.
  Send it privately. The short ID lets you identify the invitation to
  revoke. Copy the token before leaving this screen or making a request.
- **Refresh** fetches changes made by others. Leaving the screen clears
  the local view. Each command opens a new authenticated socket. After
  a timeout, refresh before trying again because a write may have succeeded.

This screen lists channels and roles. It does not yet support sending
messages, joining voice, changing roles, removing members, renaming or
deleting channels or transferring ownership. Browser identities are
separate until devices can be linked. Guest screen sharing remains
available through the existing room flow.
