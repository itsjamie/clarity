use clarity_protocol::{GroupReply, GroupSnapshot};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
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

/// A read can cancel out a new message in the same one-second window.
/// AfterRead forces exactly one authorized snapshot on the next refresh.
/// A fresh snapshot returns to Known and ending the watch discards both.
#[derive(PartialEq)]
pub(super) enum Projection {
    Known([u8; 32]),
    AfterRead,
}

/// Disabled is terminal for legacy sockets. Waiting starts following only
/// after a solicited snapshot. Changing accounts resets to Waiting. Following
/// compares freshly authorized projections and never retains grants or secrets.
pub(super) enum Watch {
    Disabled,
    Waiting,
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
