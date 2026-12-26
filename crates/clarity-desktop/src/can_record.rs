//! What this computer can record, found out before anyone tries. An entry of a menu that can only
//! fail is not there.
use super::files::Offers;
use clarity_client::clip::Recorder;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// ```text
/// Unknown   --a server takes voice messages and videos--> Checking
/// Checking  --the answer-->                               Known
/// Checking  --the check died-->                           Known, with nothing to offer
/// ```
///
/// The parts it needs do not come or go while the app runs, so Known is the end.
#[derive(Default)]
pub(super) enum CanRecord {
    #[default]
    Unknown,
    Checking(Receiver<Offers>),
    Known(Offers),
}

impl CanRecord {
    /// The check loads parts of the media engine from disk, so it runs on a thread of its own.
    pub fn poll(&mut self, ctx: &egui::Context) {
        match self {
            Self::Unknown => {
                let (answer, answers) = channel();
                let ctx = ctx.clone();
                *self = Self::Checking(answers);
                std::thread::spawn(move || {
                    let _ = answer.send(Offers {
                        voice: Recorder::voice_gap().is_none(),
                        screen: Recorder::screen_gap().is_none(),
                    });
                    ctx.request_repaint();
                });
            }
            Self::Checking(answers) => {
                *self = match answers.try_recv() {
                    Ok(offers) => Self::Known(offers),
                    Err(TryRecvError::Disconnected) => Self::Known(Offers::default()),
                    Err(TryRecvError::Empty) => return,
                };
            }
            Self::Known(_) => {}
        }
    }

    pub fn offers(&self) -> Offers {
        match self {
            Self::Known(offers) => *offers,
            _ => Offers::default(),
        }
    }
}

#[test]
fn nothing_is_offered_until_the_computer_is_known_to_do_it() {
    let ctx = egui::Context::default();
    let (answer, answers) = channel();
    let mut can = CanRecord::Checking(answers);
    can.poll(&ctx);
    assert_eq!(can.offers(), Offers::default());
    let both = Offers {
        voice: true,
        screen: true,
    };
    answer.send(both).unwrap();
    can.poll(&ctx);
    can.poll(&ctx);
    assert_eq!(can.offers(), both);
    let mut died = CanRecord::Checking(channel().1);
    died.poll(&ctx);
    assert!(matches!(died, CanRecord::Known(offers) if offers == Offers::default()));
}
