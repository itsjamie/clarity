# Security model

## Group access

See [group permissions, identity checks and operator visibility](GROUPS.md).
Guest room credentials cannot authenticate group requests. Group invitations
and codes that link a device are bearer secrets that work once. Send them
privately and keep them out of logs, issue reports and screenshots. In a link
they follow `#`, which browsers never send to a server. The pages take them out
of the address bar at once. The server takes a code only in a message or a
request body, and stores or remembers no more than its digest.

A browser notes the whole address in its own history before a page can change
it, and no page can prevent that. A code that was used or ran out is harmless
there. An invitation that someone only looked at still works from there, so
revoke it if others use that computer.

A code that links a device gives access to everything its account can do. It
has 10 characters from the operating system's random source, about 49 bits,
and lasts ten minutes. A [limit per address](GROUPS.md#limits-and-recovery)
slows down guessing.

## Credentials and invitations

- Public room IDs contain 96 bits of OS randomness and are identifiers, not credentials.
- Presenter, viewer-invitation, and resume secrets contain 256 bits of OS randomness.
- The presenter secret is returned once and never placed in a URL. Browser presenters store it and the invitation in local and session storage for cross-tab rejoin. Closure or expiry clears the credentials. After an abrupt exit, the next page load sweeps expired entries. Older entries without a deadline get an eight-hour cleanup window. Use a private browser profile on shared computers.
- Viewer invitations use `/r/{roomId}#{secret}`. The browser reads the fragment, stores it in `sessionStorage`, and immediately removes it with `history.replaceState`.
- `/join#{code}` and `/link#{code}` work the same way. The code stays in the `sessionStorage` of its tab until it is used or turned down, so a phone that drops the page does not lose it. Once a browser has joined, it keeps a digest of the used code and the ID of the group in local storage.
- The Rust service retains domain-separated HMAC-SHA-256 digests, not raw room secrets, and compares supplied digests in constant time.
- Raw secrets use `secrecy::SecretString`; Debug output and structured application logs redact them.
- The desktop app keeps the code of an invitation or of another device in memory until it is used or turned down. It saves a digest of a used invitation with the ID of its group. An address saved for the server loses its path and everything after it.
- Windows opens `clarity-share:` links in the desktop app. The app takes a group invitation or the code of a device from one, and shows the question that pasting it shows. The link is on the command line of that start, where other programs of the same user can see it. The app reads nothing else there. For a copy that runs already, the link passes through the file `opened-link` in the [profile folder](IDENTITY.md), which that copy deletes as it reads it.

Anyone possessing an invitation can enter a public room while capacity remains. In an approval-required room, the presenter sees a self-supplied label and must approve the browser. Display names are unverified. Friends-only rooms also require proof of possession of a device key matching an allowed friend code. Review [local identity storage](IDENTITY.md) before upgrading.

## Signaling authorization

Every socket must authenticate within the configured deadline. The server assigns peer IDs and rejects pre-authentication commands, unsupported versions, role-inappropriate commands, cross-room destinations, viewer-to-viewer signaling, and SDP exchange by pending viewers. Public-room viewers become approved atomically during authentication; approval-required viewers cannot exchange SDP until the presenter admits them. Message/frame size limits, bounded queues, heartbeats, origin checks, and per-source/per-session rate limits constrain resource use.

Application logs omit names, room and peer IDs, friend codes, SDP, ICE candidates, credentials, invitations, codes for devices, TURN secrets and what people search for. Even `LOG_LEVEL=trace` does not print the messages on the sockets. The supplied proxy disables request access logging. Keep raw third-party debug logs private. Optional [browser reports](MONITORING.md) send fixed event names to the same origin without cookies or referrers.

## Browser and HTTP policy

The application emits CSP, HSTS in production, `Referrer-Policy: no-referrer`
and `X-Content-Type-Options: nosniff`. Permissions Policy denies camera
access and allows same-origin display capture. Same-origin microphone
access is allowed only where calls are enabled or the server takes voice
messages, and still requires browser permission. API secret responses use `Cache-Control: no-store`. Hashed
frontend assets are immutable. Unknown API paths return JSON.

The browser loads Space Grotesk and IBM Plex Mono from the Clarity
origin. The web build uses the desktop font files and serves their
notices at `/assets/font-licenses.txt`. No external font service or
exception to the same-origin content policy is required.

Production should keep frontend and API on one HTTPS origin. `ALLOWED_ORIGINS` is an explicit comma-separated allowlist; do not use wildcard origins. Credentials are sent only inside authenticated WSS messages, never in a WebSocket URL or query string.

## GIFs from another service

With groups enabled, the server asks [GifSnap](GROUPS.md#gifs) for GIFs
unless `GROUPS_GIFS` is `off`. It contacts no other outside service. Browsers
load GIFs from the Clarity origin only, so the content policy above has no
exception for them.

GifSnap learns the address of the server, the words of a search and the
names of GIFs, but nothing about members. An app sends the words in the body
of a request, because addresses end up in logs.

The server does not trust the answers. It asks fixed addresses over HTTPS,
accepts only plain file names, follows no redirects and limits time, size
and the number of requests. It passes on only what begins like a GIF or is
a whole WebP, with that content type and a policy that allows nothing
(`default-src 'none'; sandbox`). Its errors say nothing about the cause.

A random pass of 128 bits keeps strangers from using the server to reach
GifSnap. Every group snapshot carries it. It is the same for all members,
says nothing about them and opens nothing else. It changes when the server
restarts. Until then a removed member can still use it. The server also
refuses pictures to pages of other sites.

All members share what the server has in memory. An answer from there takes
as long as GifSnap took for it, up to two seconds, and uses up as much of
what one address may load. So nobody can measure whether others have looked
at a GIF or searched for the same words. A gap remains while GifSnap is down
or very slow, or while somebody keeps all requests to it busy: then only what
is in memory arrives as usual.

The address of a picture holds the pass and the name of the GIF, because an
image element cannot send them in any other way. The server never logs it.
The supplied proxy keeps no access log. It still writes a line with the
member's IP address when a request fails, or when somebody leaves before a
picture is complete. The filter in `deploy/caddy/Caddyfile` cuts the name and
the pass out of that line. With a proxy of your own, do the same.

## TURN credentials

The long-lived `TURN_SHARED_SECRET` exists only in the Rust and coturn environments. Authenticated sessions receive short-lived coturn REST credentials derived with HMAC-SHA-1 solely for protocol compatibility. Rotate the shared secret during a maintenance window; existing credentials signed with the old value stop working when coturn switches. Room/resume HMAC key rotation invalidates active credentials and therefore also requires a restart window.

Generate three independent keys, for example:

```bash
openssl rand -base64 48
openssl rand -base64 48
openssl rand -base64 48
```

Do not commit `.env`, include it in support bundles, or place secrets in process arguments. Restrict it to the deployment account (`chmod 600 .env`).

## Threat and privacy limits

- Direct WebRTC exposes ICE network endpoints to the connected peer. TURN relay reduces direct peer-IP exposure but does not make viewers anonymous to the service operator.
- DTLS-SRTP protects media in transit, including through TURN; Clarity Share does not add application-layer end-to-end identity verification.
- A malicious modified client cannot be forced to obey display-only UI policy and can use external recording tools.
- The server takes [place and camera data](GROUPS.md#place-and-camera-data) out of pictures and videos in private groups before it stores them, whichever client sends them. The section lists what stays.
- The single VPS is a single point of failure. In-memory rooms are lost on restart.
- Rate limiting is process-local and intentionally does not replace upstream volumetric DDoS protection.
- Keep Rust, the base image, Caddy, coturn, and host packages patched. Review image digests and release notes before upgrades.

Report suspected vulnerabilities privately to the deployment operator. Avoid attaching invitations, `.env`, raw WebRTC internals, or unsanitized browser logs.
