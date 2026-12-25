use clarity_protocol::{GroupReply, GroupSnapshot, NotificationMode};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// A process-local hint only. Neither the counter nor event sources go on the wire.
#[derive(Default, Clone)]
pub(super) struct Changes(watch::Sender<u64>);

impl Changes {
    pub fn notify(&self) {
        self.0.send_modify(|revision| *revision += 1);
    }
    pub fn revision(&self) -> u64 {
        *self.0.borrow()
    }
    pub fn news(&self) -> watch::Receiver<u64> {
        self.0.subscribe()
    }
}

/// Each dedicated alert socket owns one ticket. Only an elected ticket
/// wakes the other subscriptions on drop. The registry never pins sockets.
#[derive(Default)]
pub(super) struct Ticket {
    changes: OnceLock<Changes>,
    activity: std::sync::Mutex<HashMap<String, Activity>>,
}

/// One visible, unmuted channel starts at revision zero. Newer eligible
/// unread posts advance once per snapshot. Reads, deletion and older posts
/// cannot rewind the private sequence. A mode change starts a new baseline.
/// Removal, mute or closing the socket discards the entry.
struct Activity {
    mode: NotificationMode,
    newest: i64,
    revision: u32,
}

impl Activity {
    fn sample(previous: Option<&Self>, mode: NotificationMode, newest: i64) -> Self {
        match previous {
            Some(old) if old.mode == mode => Self {
                mode,
                newest: newest.max(old.newest),
                revision: old.revision.saturating_add(u32::from(newest > old.newest)),
            },
            _ => Self {
                mode,
                newest,
                revision: 0,
            },
        }
    }
}

#[test]
fn alert_sequence_never_rewinds_on_read_or_delete_and_resets_on_mode_change() {
    use NotificationMode::{All, Mentions};
    let first = Activity::sample(None, All, 51);
    assert_eq!(first.revision, 0);
    let post = Activity::sample(Some(&first), All, 92);
    assert_eq!(post.revision, 1);
    let older = Activity::sample(Some(&post), All, 51);
    let read = Activity::sample(Some(&older), All, 0);
    let same = Activity::sample(Some(&read), All, 92);
    assert_eq!((same.newest, same.revision), (92, 1));
    let changed = Activity::sample(Some(&same), Mentions, 32);
    assert_eq!((changed.newest, changed.revision), (32, 0));
    assert_eq!(Activity::sample(Some(&changed), Mentions, 40).revision, 1);
}

impl Ticket {
    pub fn project(&self, groups: &mut [GroupSnapshot], latest: &HashMap<String, i64>) {
        let mut previous = self.activity.lock().expect("alert activity");
        let mut next = HashMap::new();
        for channel in groups.iter_mut().flat_map(|g| &mut g.channels) {
            let Some(mode @ (NotificationMode::All | NotificationMode::Mentions)) =
                channel.notification_mode
            else {
                continue;
            };
            let newest = latest.get(&channel.id).copied().unwrap_or_default();
            let activity = Activity::sample(previous.get(&channel.id), mode, newest);
            channel.alert_revision = Some(activity.revision);
            next.insert(channel.id.clone(), activity);
        }
        *previous = next;
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(changes) = self.changes.get() {
            changes.notify();
        }
    }
}

/// The SQLite worker serializes election with authorized List snapshots.
/// The first subscriber holds the account until its socket retires. A
/// different ticket can take over only after the previous one has gone.
#[derive(Default)]
pub(super) struct AlertOwners(HashMap<[u8; 32], Weak<Ticket>>);

impl AlertOwners {
    pub fn claim(&mut self, account: [u8; 32], ticket: &Arc<Ticket>, changes: &Changes) -> bool {
        if let Some(current) = self.0.get(&account).and_then(Weak::upgrade) {
            return Arc::ptr_eq(&current, ticket);
        }
        self.0.retain(|_, owner| owner.strong_count() > 0);
        ticket.changes.get_or_init(|| changes.clone());
        self.0.insert(account, Arc::downgrade(ticket));
        true
    }
}

/// A read can cancel out a new message between two looks at the list.
/// AfterRead forces exactly one authorized snapshot on the next refresh.
/// Standby suppresses pushes until election. The first snapshot after
/// promotion always establishes a fresh baseline, even on an empty account.
/// A fresh snapshot returns to Known and ending the watch discards all three.
#[derive(PartialEq)]
pub(super) enum Projection {
    /// A digest of the roster, and the `activity` of its channels apart.
    Known([u8; 32], Vec<Option<u32>>),
    AfterRead,
    Standby,
}

/// Every app with the conversation on screen reads its page again when an
/// `activity` moves, and several apps can share one command budget. So one
/// that moved alone is pushed at once five times in a row, and then every
/// three seconds.
#[derive(Default)]
pub(super) struct Pace(Option<Instant>);

impl Pace {
    fn allows(&mut self, now: Instant) -> bool {
        const EVERY: Duration = Duration::from_secs(3);
        let paid = self.0.map_or(now, |paid| paid.max(now)) + EVERY;
        let allowed = paid <= now + 5 * EVERY;
        if allowed {
            self.0 = Some(paid);
        }
        allowed
    }
}

/// Disabled is terminal for legacy sockets. Waiting starts following only
/// after a solicited snapshot. Alerts accepts a single List and follows
/// either as owner or on standby. Changing accounts resets to Waiting. Following
/// compares freshly authorized projections and never retains grants or secrets.
/// It looks at the list as soon as something changed, and then not again for
/// [`REST`], so a rush of changes goes out in few lists.
pub(super) enum Watch {
    Disabled,
    Waiting,
    Alerts,
    Following {
        account: Option<String>,
        revision: u64,
        digest: Projection,
        pace: Pace,
    },
}

pub(super) const REST: Duration = Duration::from_millis(250);

/// How many sockets look at the list at the same time, of the 64 jobs that the
/// queue takes.
pub(super) const LOOKS: usize = 8;

fn project(groups: &[GroupSnapshot]) -> Projection {
    // Invitation expiry depends on time alone. Including it would let an
    // unrelated group's next event trigger an observable update.
    let mut hash = Sha256::new();
    let mut activity = Vec::new();
    for group in groups {
        let mut channels = group.channels.clone();
        activity.extend(channels.iter_mut().map(|channel| channel.activity.take()));
        let roster = (
            &group.id,
            &group.direct,
            &group.name,
            &group.members,
            &channels,
            &group.bans,
            &group.ban_names,
            group.show_presence,
            group.show_voice,
            group.voice_enabled,
        );
        hash.update(serde_json::to_vec(&roster).expect("serializable roster"));
    }
    Projection::Known(hash.finalize().into(), activity)
}

impl Watch {
    /// Waits until this socket has to look at the list again, not before
    /// `rested`. Safe to drop and call again.
    pub async fn outdated(&self, news: &mut watch::Receiver<u64>, rested: tokio::time::Instant) {
        let Self::Following { revision, .. } = self else {
            return std::future::pending().await;
        };
        let _ = news.wait_for(|current| current != revision).await;
        tokio::time::sleep_until(rested).await;
    }

    pub fn standby(&mut self, account: Option<String>, revision: u64) {
        match self {
            Self::Alerts => {
                *self = Self::Following {
                    account,
                    revision,
                    digest: Projection::Standby,
                    pace: Pace::default(),
                }
            }
            Self::Following {
                account: current,
                revision: seen,
                digest: Projection::Standby,
                ..
            } if *current == account => *seen = revision,
            _ => {}
        }
    }

    pub fn observe(&mut self, selected: Option<String>, reply: Option<&GroupReply>, revision: u64) {
        if matches!(self, Self::Disabled) {
            return;
        }
        if let Some(GroupReply::Snapshot { groups } | GroupReply::InviteCreated { groups, .. }) =
            reply
        {
            *self = Self::Following {
                account: selected,
                revision,
                digest: project(groups),
                pace: Pace::default(),
            };
        } else if matches!(self, Self::Following { account, .. } if *account != selected) {
            *self = Self::Waiting;
        }
    }

    pub fn marked_read(&mut self) {
        if let Self::Following { digest, .. } = self {
            *digest = Projection::AfterRead;
        }
    }

    pub fn changed(&mut self, groups: &[GroupSnapshot], current: u64, now: Instant) -> bool {
        let Self::Following {
            revision,
            digest,
            pace,
            ..
        } = self
        else {
            return false;
        };
        let next = project(groups);
        let changed = *digest != next;
        if let (Projection::Known(old, _), Projection::Known(new, _)) = (&*digest, &next)
            && changed
            && old == new
            && !pace.allows(now)
        {
            return false;
        }
        *revision = current;
        *digest = next;
        changed
    }
}

#[test]
fn a_flurry_of_reactions_is_pushed_every_three_seconds_and_a_post_at_once() {
    use clarity_protocol::{ChannelKind, GroupChannel};
    let group = |activity: u64, unread| GroupSnapshot {
        id: "id".into(),
        name: "Friends".into(),
        direct: None,
        voice_enabled: None,
        show_presence: false,
        show_voice: None,
        channels: vec![GroupChannel {
            id: "chat".into(),
            name: "general".into(),
            kind: ChannelKind::Text,
            unread: Some(unread),
            mentions: Some(0),
            notification_mode: None,
            alert_revision: None,
            activity: Some(activity as u32),
        }],
        media: None,
        members: vec![],
        invites: vec![],
        bans: vec![],
        ban_names: None,
        gifs: None,
    };
    let start = Instant::now();
    let mut watch = Watch::Waiting;
    let groups = vec![group(0, 0)];
    watch.observe(None, Some(&GroupReply::Snapshot { groups }), 0);
    let mut push = |second, activity, unread| {
        let now = start + Duration::from_secs(second);
        let pushed = watch.changed(&[group(activity, unread)], activity, now);
        // Otherwise the next tick would not look again.
        let waits = matches!(watch, Watch::Following { revision, .. } if revision < activity);
        (pushed, waits)
    };
    let mut pushed = |seconds: std::ops::Range<u64>| {
        seconds
            .filter(|second| push(*second, second + 1, 0).0)
            .collect::<Vec<_>>()
    };
    assert_eq!(pushed(0..20), [0, 1, 2, 3, 4, 5, 6, 9, 12, 15, 18]);
    // The last one of them still comes when nothing else happens.
    assert_eq!(push(20, 20, 0), (false, true));
    assert_eq!(push(21, 20, 0), (true, false));
    assert_eq!(push(22, 20, 0), (false, false));
    // An unread message does not wait, and brings the number along.
    assert_eq!(push(22, 22, 1), (true, false));
    assert_eq!(push(23, 23, 1), (false, true));
    // After a quiet time everything is as at the start.
    assert_eq!(push(60, 24, 1), (true, false));
    assert_eq!(push(61, 25, 1), (true, false));
}

#[test]
fn alert_ownership_is_per_account_and_handoff_forces_one_fresh_baseline() {
    let mut owners = AlertOwners::default();
    let changes = Changes::default();
    let first = Arc::new(Ticket::default());
    let next = Arc::new(Ticket::default());
    let unrelated = Arc::new(Ticket::default());
    assert!(owners.claim([1; 32], &first, &changes));
    assert!(owners.claim([1; 32], &first, &changes));
    assert!(owners.claim([2; 32], &unrelated, &changes));
    assert!(!owners.claim([1; 32], &next, &changes));
    let mut watch = Watch::Alerts;
    watch.standby(None, changes.revision());
    watch.standby(Some("other".into()), 9);
    assert!(matches!(
        watch,
        Watch::Following {
            account: None,
            revision: 0,
            ..
        }
    ));
    drop(first);
    assert_eq!(changes.revision(), 1);
    assert!(owners.claim([1; 32], &next, &changes));
    assert!(watch.changed(&[], 1, Instant::now()));
    watch.standby(None, 1);
    assert!(!watch.changed(&[], 2, Instant::now()));
    drop(Arc::new(Ticket::default()));
    assert_eq!(changes.revision(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_follower_looks_at_a_change_at_once_and_at_the_next_after_a_rest() {
    use tokio::time::Instant;
    let changes = Changes::default();
    let mut news = changes.news();
    let start = Instant::now();
    let mut waits = async |watch: &Watch, rested| {
        let look = watch.outdated(&mut news, rested);
        let looked = tokio::time::timeout(Duration::from_secs(60), look).await;
        looked.is_ok().then(|| start.elapsed())
    };
    let reply = GroupReply::Snapshot { groups: vec![] };
    let mut watch = Watch::Waiting;
    changes.notify();
    assert_eq!(waits(&watch, start).await, None, "it has no list yet");
    watch.observe(None, Some(&reply), changes.revision());
    assert_eq!(waits(&watch, start).await, None, "nothing has changed");
    let now = start.elapsed();
    changes.notify();
    assert_eq!(waits(&watch, start).await, Some(now));
    // Nobody looked, so it stays due. The next one waits its turn.
    assert_eq!(waits(&watch, start).await, Some(now));
    watch.changed(&[], changes.revision(), std::time::Instant::now());
    changes.notify();
    let rested = Instant::now() + REST;
    assert_eq!(waits(&watch, rested).await, Some(now + REST));
}

#[test]
fn only_alert_sockets_can_wait_for_a_notification_slot() {
    for mut watch in [Watch::Disabled, Watch::Waiting] {
        watch.standby(None, 1);
        assert!(!watch.changed(&[], 2, Instant::now()));
    }
    let mut watch = Watch::Alerts;
    watch.standby(None, 1);
    watch.standby(None, 2);
    assert!(matches!(
        watch,
        Watch::Following {
            revision: 2,
            digest: Projection::Standby,
            ..
        }
    ));
}

#[test]
fn subscription_requires_a_snapshot_and_never_crosses_accounts() {
    let reply = GroupReply::Snapshot { groups: vec![] };
    let mut watch = Watch::Disabled;
    watch.observe(None, Some(&reply), 1);
    assert!(matches!(watch, Watch::Disabled));
    watch = Watch::Waiting;
    watch.observe(None, None, 1);
    assert!(!watch.changed(&[], 2, Instant::now()));
    watch.observe(Some("primary".into()), Some(&reply), 2);
    assert!(!watch.changed(&[], 3, Instant::now()));
    let mut group = GroupSnapshot {
        direct: None,
        id: "id".into(),
        name: "Friends".into(),
        channels: vec![],
        members: vec![],
        invites: vec![clarity_protocol::GroupInvite {
            id: "invite".into(),
            expires_at: 4,
        }],
        bans: vec![],
        ban_names: None,
        gifs: None,
        voice_enabled: Some(true),
        media: None,
        show_presence: true,
        show_voice: None,
    };
    assert!(watch.changed(std::slice::from_ref(&group), 4, Instant::now()));
    group.invites.clear();
    assert!(!watch.changed(&[group], 5, Instant::now()));
    watch.observe(Some("primary".into()), None, 5);
    assert!(matches!(watch, Watch::Following { .. }));
    watch.observe(None, None, 6);
    assert!(matches!(watch, Watch::Waiting));
}

#[test]
fn a_shared_name_is_worth_a_push_wherever_the_roster_shows_it() {
    use clarity_protocol::{DirectConversation, DirectState, GroupMember, GroupRole, SharedName};
    let group = |member: &str, peer: &str, banned: &str| GroupSnapshot {
        id: "id".into(),
        name: "Friends".into(),
        direct: Some(DirectConversation {
            peer: "peer".into(),
            name: Some(peer.into()),
            state: DirectState::Active,
            ended_at: None,
        }),
        voice_enabled: None,
        media: None,
        show_presence: false,
        show_voice: None,
        channels: vec![],
        members: vec![GroupMember {
            code: "member".into(),
            name: Some(member.into()),
            role: GroupRole::Member,
            blocked: false,
            online: false,
            voice_channel_id: None,
        }],
        bans: vec!["banned".into()],
        ban_names: Some(vec![SharedName {
            code: "banned".into(),
            name: banned.into(),
        }]),
        invites: vec![],
        gifs: None,
    };
    let mut watch = Watch::Waiting;
    let groups = vec![group("Ana", "Mara", "Zed")];
    watch.observe(None, Some(&GroupReply::Snapshot { groups }), 1);
    for (member, peer, banned, changed) in [
        ("Ana", "Mara", "Zed", false),
        ("Ana Q", "Mara", "Zed", true),
        ("Ana Q", "Mara Q", "Zed", true),
        ("Ana Q", "Mara Q", "Zed Q", true),
        ("Ana Q", "Mara Q", "Zed Q", false),
    ] {
        assert_eq!(
            watch.changed(&[group(member, peer, banned)], 2, Instant::now()),
            changed
        );
    }
}

#[test]
fn reading_and_receiving_in_one_tick_forces_only_one_identical_snapshot() {
    let reply = GroupReply::Snapshot { groups: vec![] };
    let mut watch = Watch::Waiting;
    watch.marked_read();
    assert!(!watch.changed(&[], 1, Instant::now()));
    watch.observe(None, Some(&reply), 1);
    watch.marked_read();
    assert!(watch.changed(&[], 2, Instant::now()));
    assert!(!watch.changed(&[], 3, Instant::now()));
    watch.marked_read();
    watch.observe(None, Some(&reply), 4);
    assert!(!watch.changed(&[], 5, Instant::now()));
    watch.marked_read();
    watch.observe(Some("another".into()), None, 6);
    assert!(!watch.changed(&[], 7, Instant::now()));
}
