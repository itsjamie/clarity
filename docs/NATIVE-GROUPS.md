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

Under **Members**, use the controls for your role to manage membership,
transfer ownership or leave. Under **Manage channels and invites**, type
a new name and select Rename beside a channel or Rename group. See
[group permissions](GROUPS.md) for the effects of removal and transfer.
Text and voice channel names are for organizing the group. Messaging and
voice calls are still pending. Guest screen sharing uses the existing room flow.

## Linked devices

1. Exchange public keys directly between your devices. Each device uses
   **Copy public key**. Never exchange a private key.
2. On the primary device with existing memberships, open **Linked devices**
   and paste the other device’s public key. Verify every character before
   granting access. The other device will have your membership privileges,
   including the ability to transfer ownership and delete groups you own.
3. On the other device, enter the primary public key under **Linked devices**
   and choose **Use this primary’s memberships**. The group identity changes
   while your local key continues to sign requests. Friends and presence
   keep using your local identity.
4. Choose **Return to this device’s groups** to switch back. The desktop
   remembers the selection until the app closes, the server changes or your
   signer changes. Re-enter the primary public key after a restart.
5. Only the primary can review or revoke grants. Use **Review linked devices**
   and verify the full public key before revocation. A revoked device loses
   access on the next request. An old view may remain until refreshed.

Device links do not recover a lost primary key. Keep the primary secure.
