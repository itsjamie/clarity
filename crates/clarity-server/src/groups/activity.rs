//! Tells a socket when a page it has read is out of date.
use super::voice::Session;
use clarity_protocol::GroupReply;
use std::collections::{HashMap, HashSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// What a command changed on the pages of conversations.
pub(super) struct Update {
    pub channels: Vec<String>,
    /// The account that did it. All its devices hear of it.
    pub by: String,
    /// The accounts and devices that cannot see it, once for every part of
    /// the change. Whoever sees one part hears of it.
    pub hidden_from: Vec<HashSet<String>>,
}

impl Update {
    pub fn reaches(&self, [account, signer]: &[String; 2]) -> bool {
        let sees = |hidden: &HashSet<_>| !hidden.contains(account) && !hidden.contains(signer);
        *account == self.by || self.hidden_from.iter().any(sees)
    }
}

/// Every socket has a number for each live conversation in its roster. The
/// number goes up by one with each change there that this reader can see. A
/// page has the number it was read at, so it is out of date once the roster
/// has another one.
///
/// A number starts anywhere, and it ends with the socket, a switch to another
/// account or the conversation. Nothing about it is stored, and it tells
/// nothing about the time before. A block by somebody else changes pages as
/// well, but never a number, because that would announce the block.
#[derive(Default)]
pub(super) struct Readers(HashMap<Uuid, Reader>);

struct Reader {
    end: CancellationToken,
    /// The account and the signing device.
    codes: [String; 2],
    numbers: HashMap<String, u32>,
}

impl Readers {
    /// Comes before `number`, because the reply already shows the change.
    pub fn tell(&mut self, update: &Update) {
        for reader in self.0.values_mut().filter(|r| update.reaches(&r.codes)) {
            for channel in &update.channels {
                if let Some(number) = reader.numbers.get_mut(channel) {
                    *number = number.wrapping_add(1);
                }
            }
        }
    }

    /// Puts the numbers of this socket into its reply.
    pub fn number(&mut self, session: &Session, codes: [String; 2], reply: &mut GroupReply) {
        match reply {
            GroupReply::Snapshot { groups } | GroupReply::InviteCreated { groups, .. } => {
                self.0.retain(|_, reader| !reader.end.is_cancelled());
                let last = self.0.remove(&session.id).filter(|r| r.codes == codes);
                let mut last = last.map(|r| r.numbers).unwrap_or_default();
                let mut numbers = HashMap::new();
                // Voice channels and archives count nothing unread either.
                let channels = groups.iter_mut().flat_map(|group| &mut group.channels);
                for channel in channels.filter(|channel| channel.unread.is_some()) {
                    let number = last.remove(&channel.id);
                    let number = number.unwrap_or_else(|| Uuid::new_v4().as_fields().0);
                    channel.activity = Some(number);
                    numbers.insert(channel.id.clone(), number);
                }
                let end = session.end.clone();
                self.0.insert(
                    session.id,
                    Reader {
                        end,
                        codes,
                        numbers,
                    },
                );
            }
            GroupReply::Messages {
                channel_id,
                activity,
                ..
            } => {
                let reader = self.0.get(&session.id).filter(|r| r.codes == codes);
                *activity = reader.and_then(|r| r.numbers.get(channel_id).copied());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::{ChannelKind, GroupChannel, GroupSnapshot};

    const ANA: [&str; 2] = ["ana", "phone"];

    /// The numbers a socket gets with its roster: of a conversation, a voice
    /// channel and an archive.
    fn list(readers: &mut Readers, session: &Session, codes: [&str; 2]) -> [Option<u32>; 3] {
        let channel = |id: &str, kind, unread| GroupChannel {
            id: id.into(),
            name: id.into(),
            kind,
            unread,
            mentions: None,
            notification_mode: None,
            alert_revision: None,
            activity: None,
        };
        let group = GroupSnapshot {
            id: "group".into(),
            name: "Friends".into(),
            direct: None,
            voice_enabled: None,
            show_presence: false,
            show_voice: None,
            channels: vec![
                channel("chat", ChannelKind::Text, Some(0)),
                channel("lounge", ChannelKind::Voice, None),
                channel("archive", ChannelKind::Text, None),
            ],
            members: vec![],
            invites: vec![],
            bans: vec![],
            ban_names: None,
            gifs: None,
            media: None,
        };
        let mut reply = GroupReply::Snapshot {
            groups: vec![group],
        };
        readers.number(session, codes.map(String::from), &mut reply);
        let GroupReply::Snapshot { groups } = reply else {
            unreachable!()
        };
        std::array::from_fn(|n| groups[0].channels[n].activity)
    }

    fn page(readers: &mut Readers, session: &Session, codes: [&str; 2]) -> Option<u32> {
        let mut reply = GroupReply::Messages {
            group_id: "group".into(),
            channel_id: "chat".into(),
            messages: vec![],
            has_older: false,
            activity: None,
            ack: None,
        };
        readers.number(session, codes.map(String::from), &mut reply);
        let GroupReply::Messages { activity, .. } = reply else {
            unreachable!()
        };
        activity
    }

    /// A change by Ben, with the people who cannot see each part of it.
    fn update(channel: &str, hidden_from: &[&[&str]]) -> Update {
        let part = |codes: &&[&str]| codes.iter().map(|code| code.to_string()).collect();
        Update {
            channels: vec![channel.into()],
            by: "ben".into(),
            hidden_from: hidden_from.iter().map(part).collect(),
        }
    }

    #[test]
    fn a_page_is_out_of_date_once_its_reader_could_see_a_change() {
        let (mut readers, session) = (Readers::default(), Session::new());
        // Nobody listed the roster yet.
        assert_eq!(page(&mut readers, &session, ANA), None);
        let [Some(mut number), None, None] = list(&mut readers, &session, ANA) else {
            panic!("only a live conversation has a number")
        };
        for (update, grows) in [
            (update("chat", &[&[]]), 1),
            (update("other", &[&[]]), 0),
            (update("chat", &[&["ana"]]), 0),
            (update("chat", &[&["phone", "cem"]]), 0),
            (update("chat", &[&["cem"]]), 1),
            // Seeing one part of several is enough, and counts once.
            (update("chat", &[&["ana"], &["phone"]]), 0),
            (update("chat", &[&["ana"], &["cem"], &[]]), 1),
            // The own account hears of everything it does.
            (update("chat", &[]), 0),
            (
                Update {
                    by: "ana".into(),
                    ..update("chat", &[])
                },
                1,
            ),
        ] {
            readers.tell(&update);
            number = number.wrapping_add(grows);
            assert_eq!(page(&mut readers, &session, ANA), Some(number));
            assert_eq!(list(&mut readers, &session, ANA)[0], Some(number));
        }
    }

    #[test]
    fn a_number_starts_anywhere_and_ends_with_its_socket_or_account() {
        let (mut readers, session) = (Readers::default(), Session::new());
        let first = list(&mut readers, &session, ANA)[0];
        assert_eq!(page(&mut readers, &session, ["ben", "phone"]), None);
        assert_ne!(
            list(&mut readers, &session, ["ben", "phone"])[0],
            first,
            "another account"
        );
        assert_ne!(list(&mut readers, &session, ANA)[0], first);
        let other = Session::new();
        let second = list(&mut readers, &other, ANA)[0];
        assert_ne!(second, first, "another socket");
        // It goes on from the highest number with the lowest.
        let reader = readers.0.get_mut(&other.id).unwrap();
        reader.numbers.insert("chat".into(), u32::MAX);
        readers.tell(&update("chat", &[&[]]));
        assert_eq!(page(&mut readers, &other, ANA), Some(0));
        session.end.cancel();
        list(&mut readers, &other, ANA);
        assert_eq!(readers.0.len(), 1);
    }
}
