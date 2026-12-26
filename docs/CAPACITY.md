# Capacity and load tests

The [voice experiment](VOICE-LAB.md) records the separate ten-peer local
mesh and forwarding results and the [Hetzner WAN trial](VOICE-LAB.md#hetzner-staging-comparison). The room limits below apply to guest shares.

## Private group traffic and cost

On 2026-12-21 a disposable Compose project in Helsinki (HEL1) ran the
app and LiveKit alongside staging on two x86 vCPUs, about
4 GB RAM and a 40 GB disk. Each test service was capped at 0.75 CPU.
Ten synthetic speakers on one Windows computer sent audio. Two also
presented 1080p canvas sources and one person watched both with one
display audio track. Signaling went through SSH and media over direct
UDP. See the [mixed WAN test](VOICE-LAB.md#remote-mixed-media-check).

The shared app and SFU network namespace transmitted 121,888,367 bytes
and received 44,412,609 bytes in 100 seconds of steady operation.
That is 9.75 Mbps out and 3.55 Mbps in, including transport overhead.
The counters exclude other containers and the host's SSH encapsulation.
One Docker sample showed 30% CPU and 92 MiB for voice, 1% and 12 MiB
for the debug app. This snapshot cannot establish peak headroom.

| Workload | Outbound Mbps | Decimal GB/hour | 60 hours/month |
| --- | ---: | ---: | ---: |
| Ten continuous voices with redundancy, earlier whole-host sample | 8.59 | 3.87 | 232 GB |
| Ten voices, two shares, one viewer, chat | 9.75 | 4.39 | 263 GB |
| Same mixed example plus eight more viewers each receiving two 8 Mbps streams | 137.75 | 61.99 | 3,719 GB |

The last row is a bandwidth scenario, untested at that fan-out. It adds
video payload only. Do not subtract the first row from the second to
infer screen bitrate. The audio sources and counter boundaries differ.
Multiply outbound Mbps by 0.45 and monthly call hours for decimal GB.
Budget separately for content complexity, retries, TURN, guest shares,
attachments, GIFs, backups and other services on the same host.

[GIFs](GROUPS.md#gifs) go through the server. One of 1 MB that ten people
see costs about 1 MB in and 10 MB out. Browsers keep it for a day. In memory
all GIFs together take at most 192 MB.

For a comparable [CX23 in Finland](https://www.hetzner.com/cloud/cost-optimized/),
budget about **€5.99/month before tax** using the
[June 2026 new-order figure](https://if.codes/blog/hetzner-2026-price-round-decision-sheet)
of €5.49 plus [one public IPv4](https://docs.hetzner.com/cloud/servers/primary-ips/overview/)
at €0.50. The examples fit the 20 TB EU allowance in isolation, so
estimated incremental transfer cost is zero while combined traffic stays
within it. [Hetzner bills outgoing traffic](https://docs.hetzner.com/cloud/billing/faq/).
Add the domain, encrypted off-host storage, optional backups and tax.
Check the actual plan, currency, discounts and usage in the billing
console before relying on this estimate. Guest OS resources alone cannot
identify a contract. The experiment used existing capacity.

## Concurrent group messages

Run `cargo test --locked -p clarity-server --test presence fifteen_writers -- --nocapture`.
Fifteen authenticated loopback clients post ten batches of fifteen messages
to a single text channel backed by a temporary SQLite file. Each client
waits for its own acknowledgement and each batch waits for all replies.
After a graceful restart each client replays its first nonce. A reader
walks every history page and checks each acknowledged ID, author and body
exactly once.

On Windows the debug test completed 150 writes in 173 ms with 9.4 ms
median, 16.9 ms p95 and 17.7 ms maximum request-to-reply time. The mixed
media test was running in a separate instance. This short burst measures
local acknowledgements. It excludes UI polling and WAN delay.
The default group command budget is 240 per source per minute. Fifteen
browser tabs behind one address read their groups every thirty seconds and the
messages on screen once a minute, which takes about 45 commands per minute.
After a post, an edit, a deletion or a reaction each tab that shows the channel
reads it once more. While somebody reacts without a pause, it does that three
times and then once every five seconds, which takes fifteen tabs to about 210
commands per minute. A tab in the background waits until someone looks at it
again. A tab that is refused waits five seconds.
Leave headroom for joins, refresh and retries.
The write trial uses the default command budget without background polls.

## Shared address workload

Use the [Linux test binary and isolated container](GROUP-RECOVERY.md#live-writes-when-disk-space-runs-out)
and run the following from the repository root.

```sh
bash scripts/test-group-workload.sh "$test_binary" clarity-share:ci 240
bash scripts/test-group-workload.sh "$test_binary" clarity-share:ci 600
```

Fifteen authenticated WebSocket clients share a source address. Every
five seconds one posts and all fifteen request history. Fourteen readers
acknowledge the new post. All clients request their groups every thirty
seconds. Each run has 36 rounds over 175 seconds. Setup shares the same
rolling window but is excluded from the latency and command counts.
Clients keep trying on schedule after rate limiting. Rejected posts
produce no read acknowledgements. Deliveries count readers that fetched
the matching post, even if the subsequent read marker was rate limited.

On Hetzner, the default 240-command budget admitted 690 commands after
setup and limited 256. It accepted 21 of 36 posts and delivered 280 of 504
possible reader copies. Posting resumed on the original connections after
older charges expired. Accepted commands had 53.6 ms p95 latency.

With a 600-command shared allowance and a 240-command socket limit, the
same workload completed 1,170 measured commands without rate limiting.
All 36 posts reached all 14 other readers (504 deliveries). Median
request latency was 30.3 ms, p95 was 69.2 ms and maximum was 109.6 ms.
The separate 150-write burst took 1.19 seconds on this host during a
two-thread test run. Its p95 was 130.6 ms.

For a private group expecting 15 active chat clients behind one address,
trial `GROUP_COMMAND_RATE_LIMIT=600` while keeping `SIGNAL_RATE_LIMIT=240`.
The override only changes the shared command allowance. A single socket
remains capped and recovery, file and connection limits remain separate.
Check queue pressure and rate-limit counters before increasing exposure.
These debug measurements used container loopback, a tmpfs database,
a one-CPU quota and 128 MiB memory limit. They do not include network
delay, physical disk latency, UI rendering, voice or retransmission.

## Admission limits

All budgets are per server process. Rate limits use an IPv4 address or
IPv6 /64 after trusted proxy resolution. IPv4-mapped addresses share the
native IPv4 bucket. Clients sharing a network also share the source budget. The default of 500 rooms includes rooms
waiting for a presenter. A viewer cannot claim a room. The server checks the
120-second unclaimed deadline on authentication and sweeps once a second.
The first limit reached wins, including the room's own expiry.

| Variable | Default | Scope |
| --- | ---: | --- |
| MAX_ROOMS | 500 | Registry entries, including unclaimed rooms |
| MAX_UNCLAIMED_ROOMS | 128 | Subset awaiting first presenter authentication |
| MAX_WEBSOCKETS | 2000 | Both WebSocket routes, including upgrades and pending authentication |
| MAX_UNAUTHENTICATED_WEBSOCKETS | 128 | Until successful authentication |
| MAX_PRESENCE_WEBSOCKETS | 1000 | Subset of the global WebSocket limit |
| MAX_PRESENCE_HISTORY | 4096 | Offline identities and closed room tombstones, each independently |
| MAX_RATE_LIMIT_KEYS | 65536 | Distinct scope and source buckets across shards |
| MAX_PENDING_VIEWERS | 16 | Per room, separate from admitted viewers |
| WS_OUTBOUND_QUEUE_CAPACITY | 128 | Per signaling or presence writer. Presence reserves at least two slots for the initial snapshot and request list. |
| WS_MAX_MESSAGE_BYTES | 262144 | Individual signaling frame/message limit |

Room and socket exhaustion return HTTP 503. Rate limits return 429. The
minute sweep recovers idle rate-limit keys. While full, new keys are denied
without evicting active limits. Presence evicts the oldest offline identities
and closed rooms first. Offline requests may disappear on eviction. Closure
tombstones last at most five minutes. Reconnect with a fresh presence snapshot.

These defaults leave space for short join bursts while bounding retained state.
The server cannot host 500 full rooms under the default socket budget.
Ten viewers plus one presenter require eleven signaling sockets per full room.
Allow additional capacity for presence, pending joins and reconnect overlap.
A cap on socket count alone does not guarantee a memory ceiling. Measure peak
RSS with your actual message sizes, queue depths and slow consumers.

## Reproduce the signaling test

From the repository root with a built web dist, set CLARITY_LOAD_ROOMS to
an integer from 1 through 100. The default is 20.

```powershell
$env:CLARITY_LOAD_ROOMS = '100'
cargo test --locked -p clarity-server --test application signaling_load -- --ignored --exact --nocapture
```

The harness sets the unclaimed budget to 500 for the abandonment phase.
The default 128 matches the unauthenticated socket budget and limits the
share of room slots a burst of abandoned links can occupy. Each first
presenter claim returns one slot even while the room stays active.

The harness binds only to localhost and starts a disposable server. It raises
per-source test budgets for the shared loopback IP, admits ten viewers per
room, leaves their sockets unread after admission, then closes each room and
checks that all actors and permits are released. Three waves are followed by
500 abandoned rooms with an accelerated unclaimed lifetime. Run the
[media soak](NATIVE.md) separately.

On Windows on 2026-12-20, a debug build with 100 rooms (1,100 sockets) per
wave took 861, 854 and 860 ms to admit the complete wave. All three returned
to zero, and the 500 unclaimed rooms were reclaimed. A repeat after the
separate unclaimed limit and presence fixes took 889, 896 and 864 ms. At 20 rooms the observed
times were 222, 176 and 177 ms. These measurements include local HTTP and
WebSocket setup and exclude encoding, TURN and external network latency.
The static Linux image uses musl. Measure its allocator and CPU use under load on the intended host before using these Windows timings for sizing.

## Relay sizing

For N viewers at a measured average of B megabits/s per viewer, allow N × B
presenter upload. If every path is relayed, provision approximately N × B in
each direction at the relay plus transport overhead. At 10 viewers and
8 Mb/s each, one hour sends roughly 36 GB out of the relay before overhead.
Multiply egress GB by your host's incremental price and account for any
ingress charges. Set bandwidth and spend alerts with the provider.

Each candidate transport and overlapping ICE generation may allocate
additional relay ports. The default range has 101 UDP ports. The coturn
per-user quota is 64, total quota 200 and per-session bandwidth ceiling
10,000,000 bytes/s. Ports or network bandwidth can run out first. Check
allocation failures, port utilization, NIC saturation, packet loss and
provider usage before increasing any limit. Repeat [relay verification](RELAY.md)
on representative hardware and retain headroom for restarts.
