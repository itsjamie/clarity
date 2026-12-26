//! Your rooms that stay open on the server for a while after you left them, and the way back.

use std::time::{Duration, Instant};

use clarity_client::rooms::close_room;
use clarity_identity::CaptureProfile;
use clarity_protocol::RoomAccessPolicy;
use secrecy::SecretString;
use url::Url;

use crate::presenter::AudioScope;

/// A room of yours that nobody runs, with what it takes to run it again as it was opened.
#[derive(Clone, Debug)]
pub struct LeftRoom {
    pub server: String,
    pub room_id: String,
    pub viewer_url: String,
    pub presenter_secret: SecretString,
    pub access_policy: RoomAccessPolicy,
    pub audio_scope: AudioScope,
    /// "Share sound" was off.
    pub silenced: bool,
    pub profile: CaptureProfile,
    /// When the server closes it.
    pub closes_at: Instant,
}

/// The same room, whenever it was left.
impl PartialEq for LeftRoom {
    fn eq(&self, other: &Self) -> bool {
        self.room_id == other.room_id
    }
}

impl LeftRoom {
    /// "48 seconds". Never none, because it still is open.
    pub fn closes_in(&self, now: Instant) -> String {
        in_words(self.closes_at.saturating_duration_since(now))
    }

    /// Tells the server, which may take a while.
    pub async fn close(self) {
        let Ok(server) = Url::parse(&self.server) else {
            return;
        };
        let stays = self.closes_at.saturating_duration_since(Instant::now());
        if let Err(error) = close_room(&server, self.room_id, &self.presenter_secret, stays).await {
            eprintln!("clarity: a room that was left may still be open: {error}");
        }
    }
}

/// A short time in a sentence, such as "5 minutes" or "48 seconds". It is never nothing.
pub fn in_words(left: Duration) -> String {
    match left.as_secs_f32().ceil() as u64 {
        0 | 1 => "1 second".to_owned(),
        seconds @ 2..120 => format!("{seconds} seconds"),
        seconds => format!("{} minutes", (seconds + 30) / 60),
    }
}

/// The rooms that you left without closing them.
///
/// ```text
/// a room you host --leave-->  open      while the server waits for you
/// open --go back | closes_at--> gone
/// open --close-->             closing   off the list at once
/// closing --take_closing-->   gone      the app loop tells the server
/// ```
///
/// The server closes a room by its own clock. This only says how long there is a way back, and the
/// server's answer decides. Nothing here is ever saved, because of the secrets, so after a restart
/// nothing leads back.
#[derive(Default)]
pub struct LeftRooms {
    /// The last one first.
    open: Vec<LeftRoom>,
    closing: Vec<LeftRoom>,
}

impl LeftRooms {
    pub fn add(&mut self, room: LeftRoom, now: Instant) {
        self.open
            .retain(|known| known.closes_at > now && *known != room);
        self.open.insert(0, room);
    }

    /// This app runs it again.
    pub fn forget(&mut self, room: &LeftRoom) {
        self.open.retain(|known| known != room);
    }

    pub fn close(&mut self, room: LeftRoom) {
        self.forget(&room);
        self.closing.push(room);
    }

    pub fn take_closing(&mut self) -> Vec<LeftRoom> {
        std::mem::take(&mut self.closing)
    }

    pub fn open(&self, now: Instant) -> impl Iterator<Item = &LeftRoom> {
        self.open.iter().filter(move |room| room.closes_at > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(id: &str, closes_at: Instant) -> LeftRoom {
        LeftRoom {
            server: String::new(),
            room_id: id.to_owned(),
            viewer_url: format!("https://clarity.example/r/{id}#k"),
            presenter_secret: SecretString::from("secret"),
            access_policy: RoomAccessPolicy::Public,
            audio_scope: AudioScope::Off,
            silenced: false,
            profile: CaptureProfile::Text,
            closes_at,
        }
    }

    #[test]
    fn a_left_room_is_listed_until_it_closes_or_somebody_runs_it() {
        let now = Instant::now();
        let after = |seconds| now + Duration::from_secs(seconds);
        let open = |rooms: &LeftRooms, now| -> Vec<String> {
            rooms.open(now).map(|room| room.room_id.clone()).collect()
        };
        let mut rooms = LeftRooms::default();
        rooms.add(left("A", after(20)), now);
        rooms.add(left("B", after(60)), now);
        assert_eq!(open(&rooms, now), ["B", "A"]);
        assert_eq!(open(&rooms, after(20)), ["B"], "its time is over");
        rooms.forget(&left("B", now));
        assert_eq!(open(&rooms, now), ["A"]);
        // Left twice, it still is one room.
        rooms.add(left("A", after(90)), after(30));
        assert_eq!(open(&rooms, after(30)), ["A"]);
        rooms.close(left("A", now));
        assert_eq!(open(&rooms, after(30)), [""; 0], "at once");
        assert_eq!(rooms.take_closing(), [left("A", now)]);
        assert_eq!(rooms.take_closing(), [], "the server is told once");
    }

    #[test]
    fn nothing_keeps_the_secret_of_a_room_that_is_over() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut rooms = LeftRooms::default();
        rooms.add(left("A", later), now);
        rooms.add(left("B", later + Duration::from_secs(60)), later);
        assert_eq!(rooms.open, [left("B", now)]);
    }

    #[test]
    fn the_time_that_is_left_is_said_in_words() {
        for (milliseconds, words) in [
            (0, "1 second"),
            (900, "1 second"),
            (1_100, "2 seconds"),
            (47_100, "48 seconds"),
            (60_000, "60 seconds"),
            (119_000, "119 seconds"),
            (119_100, "2 minutes"),
            (300_000, "5 minutes"),
            (599_000, "10 minutes"),
        ] {
            let time = Duration::from_millis(milliseconds);
            assert_eq!(in_words(time), words, "{milliseconds}");
        }
    }
}
