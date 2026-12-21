use clarity_protocol::{GroupReply, GroupSnapshot, NotificationMode};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{
    Arc, OnceLock, Weak,
    atomic::{AtomicU64, Ordering},
};

/// A process-local hint only. Neither the counter nor event sources go on the wire.
#[derive(Default, Clone)]
pub(super) struct Changes(Arc<AtomicU64>);

impl Changes {
    pub fn notify(&self) {
        self.0.fetch_add(1, Ordering::Release);
    }
    pub fn revision(&self) -> u64 {
        self.0.load(Ordering::Acquire)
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

/// A read can cancel out a new message in the same one-second window.
/// AfterRead forces exactly one authorized snapshot on the next refresh.
/// Standby suppresses pushes until election. The first snapshot after
/// promotion always establishes a fresh baseline, even on an empty account.
/// A fresh snapshot returns to Known and ending the watch discards all three.
#[derive(PartialEq)]
pub(super) enum Projection {
    Known([u8; 32]),
    AfterRead,
    Standby,
}

/// Disabled is terminal for legacy sockets. Waiting starts following only
/// after a solicited snapshot. Alerts accepts a single List and follows
/// either as owner or on standby. Changing accounts resets to Waiting. Following
/// compares freshly authorized projections and never retains grants or secrets.
pub(super) enum Watch {
    Disabled,
    Waiting,
    Alerts,
    Following {
        account: Option<String>,
        revision: u64,
        digest: Projection,
    },
}

fn fingerprint(groups: &[GroupSnapshot]) -> [u8; 32] {
    // Invitation expiry depends on time alone. Including it would let an
    // unrelated group's next event trigger an observable update.
    let mut hash = Sha256::new();
    for group in groups {
        let roster = (
            &group.id,
            &group.direct,
            &group.name,
            &group.members,
            &group.channels,
            &group.bans,
            group.show_presence,
            group.show_voice,
            group.voice_enabled,
        );
        hash.update(serde_json::to_vec(&roster).expect("serializable roster"));
    }
    hash.finalize().into()
}

impl Watch {
    pub fn standby(&mut self, account: Option<String>, revision: u64) {
        match self {
            Self::Alerts => {
                *self = Self::Following {
                    account,
                    revision,
                    digest: Projection::Standby,
                }
            }
            Self::Following {
                account: current,
                revision: seen,
                digest: Projection::Standby,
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
                digest: Projection::Known(fingerprint(groups)),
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

    pub fn changed(&mut self, groups: &[GroupSnapshot], current: u64) -> bool {
        let Self::Following {
            revision, digest, ..
        } = self
        else {
            return false;
        };
        *revision = current;
        let next = Projection::Known(fingerprint(groups));
        let changed = *digest != next;
        *digest = next;
        changed
    }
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
    assert!(watch.changed(&[], 1));
    watch.standby(None, 1);
    assert!(!watch.changed(&[], 2));
    drop(Arc::new(Ticket::default()));
    assert_eq!(changes.revision(), 1);
}

#[test]
fn only_alert_sockets_can_wait_for_a_notification_slot() {
    for mut watch in [Watch::Disabled, Watch::Waiting] {
        watch.standby(None, 1);
        assert!(!watch.changed(&[], 2));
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
    assert!(!watch.changed(&[], 2));
    watch.observe(Some("primary".into()), Some(&reply), 2);
    assert!(!watch.changed(&[], 3));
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
        voice_enabled: Some(true),
        show_presence: true,
        show_voice: None,
    };
    assert!(watch.changed(std::slice::from_ref(&group), 4));
    group.invites.clear();
    assert!(!watch.changed(&[group], 5));
    watch.observe(Some("primary".into()), None, 5);
    assert!(matches!(watch, Watch::Following { .. }));
    watch.observe(None, None, 6);
    assert!(matches!(watch, Watch::Waiting));
}

#[test]
fn reading_and_receiving_in_one_tick_forces_only_one_identical_snapshot() {
    let reply = GroupReply::Snapshot { groups: vec![] };
    let mut watch = Watch::Waiting;
    watch.marked_read();
    assert!(!watch.changed(&[], 1));
    watch.observe(None, Some(&reply), 1);
    watch.marked_read();
    assert!(watch.changed(&[], 2));
    assert!(!watch.changed(&[], 3));
    watch.marked_read();
    watch.observe(None, Some(&reply), 4);
    assert!(!watch.changed(&[], 5));
    watch.marked_read();
    watch.observe(Some("another".into()), None, 6);
    assert!(!watch.changed(&[], 7));
}
