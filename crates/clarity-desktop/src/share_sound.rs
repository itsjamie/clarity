//! The sound that goes with a captured screen, in a call and in a recording: the sound of one app, and
//! none until somebody chooses it.
use crate::{share_picker::Helper, theme::Palette, ui::Select};
use clarity_client::{
    audio_apps::AudioApplication,
    voice::{ShareAudio, share_applications},
};
use egui::Ui;
use tokio::sync::oneshot;

type Snapshot = Result<Vec<AudioApplication>, ()>;

/// Which app's sound goes with what is captured next.
///
/// - `apps` is what plays something: `Unknown`, `Loading`, then `Found` or
///   `Unavailable`. The receiver of Loading owns the only answer, and another
///   look starts over.
/// - `wanted` is the app whose sound somebody chose, for this source or for the
///   one that is shared now. Another source doesn't take that back, so the
///   picker has it chosen from the start. No sound goes along that nobody chose.
/// - Only an app that plays something can go along. One that ended its sound
///   stays wanted until something else is chosen, and the picker says so.
/// - Whatever ends the picker drops both. A source that is submitted takes its
///   app along, so the choice ends with it.
#[derive(Default)]
pub struct Sound {
    pub apps: Apps,
    pub wanted: Option<AudioApplication>,
}

#[derive(Default)]
pub enum Apps {
    #[default]
    Unknown,
    Loading(oneshot::Receiver<Snapshot>),
    Found(Vec<AudioApplication>),
    Unavailable,
}

pub enum Choice {
    Find(oneshot::Receiver<Snapshot>),
    Found(Snapshot),
    /// One of the apps, or none.
    Pick(Option<usize>),
}

impl Sound {
    pub fn wanting(wanted: Option<AudioApplication>) -> Self {
        Self {
            wanted,
            ..Self::default()
        }
    }

    pub fn apply(&mut self, choice: Choice) {
        match choice {
            Choice::Find(rx) => self.apps = Apps::Loading(rx),
            Choice::Found(apps) if matches!(self.apps, Apps::Loading(_)) => {
                self.apps = apps.map_or(Apps::Unavailable, Apps::Found);
            }
            Choice::Found(_) => {}
            Choice::Pick(None) => self.wanted = None,
            Choice::Pick(Some(i)) => {
                if let Some(app) = self.offers().get(i) {
                    self.wanted = Some(app.clone());
                }
            }
        }
    }

    /// What there is to choose from. Until it is known what plays something,
    /// that is the app that is wanted.
    fn offers(&self) -> &[AudioApplication] {
        match &self.apps {
            Apps::Unknown | Apps::Loading(_) => self.wanted.as_slice(),
            Apps::Found(apps) => apps,
            Apps::Unavailable => &[],
        }
    }

    /// Which of them is chosen. An app that started something else since has
    /// another number. Of several with its name nobody can know which is meant.
    fn chosen(&self) -> Option<usize> {
        let (offers, wanted) = (self.offers(), self.wanted.as_ref()?);
        let exactly = |app: &AudioApplication| app.same_stream(wanted);
        offers.iter().position(exactly).or_else(|| {
            let same = |app: &AudioApplication| app.binary == wanted.binary;
            let mut named = offers.iter().enumerate().filter(|(_, app)| same(app));
            let (only, _) = named.next()?;
            named.next().is_none().then_some(only)
        })
    }

    pub fn selection(&self) -> Option<&AudioApplication> {
        self.offers().get(self.chosen()?)
    }

    /// Hands the selection to the source it was made for.
    pub fn submit(&mut self) -> ShareAudio {
        let chosen = std::mem::take(self).selection().cloned();
        chosen.map_or(ShareAudio::Off, ShareAudio::Application)
    }

    pub fn poll(&mut self) {
        let Apps::Loading(rx) = &mut self.apps else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => self.apply(Choice::Found(result)),
            Err(oneshot::error::TryRecvError::Closed) => self.apply(Choice::Found(Err(()))),
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
    }

    /// Finds out what plays something now. An app that is there and chosen stays.
    pub fn look(&mut self, helper: Helper) {
        let there = matches!(self.apps, Apps::Found(_)) && self.selection().is_some();
        if !crate::trial() && !there {
            self.find(helper);
        }
    }

    fn find(&mut self, (rt, ctx): Helper) {
        let (tx, rx) = oneshot::channel();
        self.apply(Choice::Find(rx));
        let wake = ctx.clone();
        rt.spawn_blocking(move || {
            let _ = tx.send(share_applications().ok_or(()));
            wake.request_repaint();
        });
    }
}

impl Sound {
    /// The list of apps that play sound, `width` wide.
    pub fn select(&mut self, ui: &mut Ui, pal: &Palette, width: f32) {
        let names = told_apart(self.offers());
        let mut options = vec![(None, "No sound")];
        options.extend(names.iter().enumerate().map(|(i, app)| (Some(i), &**app)));
        let select = Select::new("Sound").width(width);
        if let Some(chosen) = select.show(ui, pal, &options, self.chosen()) {
            self.apply(Choice::Pick(chosen));
        }
    }

    /// What the choice means, or why there is none. `verb` is what happens to the picture:
    /// "shared", "recorded".
    pub fn about(&self, verb: &str) -> String {
        match (&self.apps, &self.wanted) {
            (Apps::Unknown, None) => format!("Only the picture is {verb}."),
            (Apps::Unknown | Apps::Loading(_), _) => "Looking for apps that play sound…".into(),
            (Apps::Unavailable, _) => format!("Sound can't be {verb} on this computer."),
            (Apps::Found(_), Some(wanted)) if self.chosen().is_none() => {
                let name = wanted.display_name();
                format!("The sound from {name} has ended. Only the picture is {verb}.")
            }
            (Apps::Found(_), Some(_)) if cfg!(windows) => {
                "Everything this app plays, in other tabs too.".into()
            }
            (Apps::Found(_), Some(_)) => "What this app plays now goes with the picture.".into(),
            (Apps::Found(apps), None) if apps.is_empty() => {
                "Apps show up here while they play sound.".into()
            }
            (Apps::Found(_), None) => {
                format!("Only the picture is {verb}. An app's sound can go with it.")
            }
        }
    }
}

/// What the apps are called. Those that share a name, such as two tabs of one browser, have a
/// number after it.
fn told_apart(apps: &[AudioApplication]) -> Vec<String> {
    let names: Vec<_> = apps.iter().map(AudioApplication::display_name).collect();
    let count = |name: &String, names: &[String]| names.iter().filter(|it| *it == name).count();
    let told = |(i, name): (usize, &String)| match count(name, &names) {
        1 => name.clone(),
        _ => format!("{name} {}", count(name, &names[..=i])),
    };
    names.iter().enumerate().map(told).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn application() -> AudioApplication {
        AudioApplication {
            serial: 42,
            binary: Some("media".into()),
            label: "Music".into(),
        }
    }

    /// Another app, or another stream of the same one.
    fn other(serial: u64, binary: &str) -> AudioApplication {
        AudioApplication {
            serial,
            binary: Some(binary.into()),
            label: "Another song".into(),
        }
    }

    #[test]
    fn sound_requires_a_choice_from_what_plays_now() {
        let mut sound = Sound::default();
        assert!(sound.selection().is_none());
        let (late, rx) = oneshot::channel();
        sound.apply(Choice::Find(rx));
        sound.apply(Choice::Find(oneshot::channel().1));
        assert!(late.send(Ok(vec![application()])).is_err(), "too late");
        sound.apply(Choice::Found(Err(())));
        assert!(matches!(sound.apps, Apps::Unavailable));
        sound.apply(Choice::Found(Ok(vec![application()])));
        assert!(matches!(sound.apps, Apps::Unavailable), "nobody asked");
        sound.apply(Choice::Find(oneshot::channel().1));
        sound.apply(Choice::Found(Ok(vec![application()])));
        assert!(sound.selection().is_none(), "nobody chose it");
        sound.apply(Choice::Pick(Some(1)));
        assert!(sound.selection().is_none(), "there is no second one");
        sound.apply(Choice::Pick(Some(0)));
        assert_eq!(sound.selection(), Some(&application()));
    }

    #[test]
    fn another_app_or_no_sound_can_be_chosen_until_something_is_shared() {
        let browser = other(43, "browser");
        let mut sound = Sound {
            apps: Apps::Found(vec![application(), browser.clone()]),
            wanted: Some(application()),
        };
        sound.apply(Choice::Pick(Some(1)));
        assert_eq!(sound.selection(), Some(&browser));
        sound.apply(Choice::Pick(Some(2)));
        assert_eq!(sound.selection(), Some(&browser), "there is no third one");
        sound.apply(Choice::Pick(None));
        assert!(sound.selection().is_none());
        assert_eq!(sound.offers().len(), 2);
        // Another look does not bring it back.
        sound.apply(Choice::Find(oneshot::channel().1));
        assert!(sound.selection().is_none() && sound.offers().is_empty());
        sound.apply(Choice::Found(Ok(vec![browser.clone()])));
        assert!(sound.selection().is_none());
        sound.apply(Choice::Pick(Some(0)));
        assert!(matches!(sound.submit(), ShareAudio::Application(app) if app == browser));
        assert!(matches!(sound.submit(), ShareAudio::Off), "used up");
    }

    #[test]
    fn the_app_that_is_wanted_is_found_again_and_never_another_one() {
        let mut sound = Sound::wanting(Some(application()));
        assert_eq!(sound.selection(), Some(&application()), "before any look");
        sound.apply(Choice::Find(oneshot::channel().1));
        assert_eq!(sound.selection(), Some(&application()), "and during it");
        let browser = || other(43, "browser");
        let next = || other(44, "media");
        for (apps, chosen) in [
            (vec![browser(), application()], Some(1)),
            // It plays the next song.
            (vec![browser(), next()], Some(1)),
            (vec![next(), application()], Some(1)),
            // Either could be meant.
            (vec![next(), other(45, "media")], None),
            // It has ended. The number belongs to something else now.
            (vec![browser(), other(42, "game")], None),
            (vec![], None),
        ] {
            sound.apps = Apps::Found(apps);
            assert_eq!(sound.chosen(), chosen);
        }
        assert_eq!(sound.wanted, Some(application()), "it may come back");
        sound.apps = Apps::Unavailable;
        assert!(sound.selection().is_none());
    }

    #[test]
    fn a_sound_that_has_ended_is_said_in_a_call_and_in_a_recording() {
        let mut sound = Sound::wanting(Some(application()));
        sound.apps = Apps::Found(vec![]);
        for verb in ["shared", "recorded"] {
            let ended =
                format!("The sound from Music (media) has ended. Only the picture is {verb}.");
            assert_eq!(sound.about(verb), ended);
        }
        sound.apply(Choice::Pick(None));
        assert!(!sound.about("shared").contains("has ended"));
    }

    #[test]
    fn apps_that_share_a_name_have_a_number() {
        let app = |label: &str, binary: &str| AudioApplication {
            serial: 1,
            binary: Some(binary.into()),
            label: label.into(),
        };
        let firefox = || app("Firefox", "firefox");
        let apps = [firefox(), app("Halo", "Halo"), firefox(), firefox()];
        let named = told_apart(&apps);
        assert_eq!(named, ["Firefox 1", "Halo", "Firefox 2", "Firefox 3"]);
        // Another name for the same program is enough.
        let titled = [app("Evening walk", "firefox"), firefox()];
        assert_eq!(told_apart(&titled), ["Evening walk (firefox)", "Firefox"]);
    }
}
