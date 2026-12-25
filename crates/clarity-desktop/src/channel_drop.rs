//! A file that somebody drags from another window goes with the next message, like a chosen one.
//! On Wayland nothing arrives here, because winit does not take drops there yet.
use super::{Access, Conversation, Cursor, view::Here};
use crate::{
    icons::{self, Icon},
    ui::{layer_open, line},
};
use egui::{Color32, FontId, Id, LayerId, Order, Rect, Stroke, StrokeKind, Ui, Vec2, vec2};

impl Conversation {
    /// Takes what is dropped anywhere on the window. The mark for it covers `whole`.
    pub(super) fn takes_drops(&mut self, ui: &Ui, here: Here, whole: Rect) {
        if self.access != Access::Writable || layer_open(ui.ctx()) {
            return;
        }
        let (over, dropped) = ui.input(|input| {
            let dropped = input.raw.dropped_files.first();
            let dropped = dropped.map(|file| file.path().to_owned());
            (input.raw.hovered_files.len(), dropped)
        });
        let full = self.files.full();
        if let Some(path) = dropped.filter(|_| full.is_none()) {
            self.files.drop(here, path);
            self.cursor = Cursor::Composer;
        }
        if over > 0 {
            let words = match full {
                Some(why) => why,
                None if over > 1 => "A message takes one file. Drop to attach the first.",
                None => "Drop a file to attach it",
            };
            mark(ui, here, whole, full.is_none(), words);
        }
    }
}

fn mark(ui: &Ui, here: Here, whole: Rect, free: bool, words: &str) {
    let (icon, edge) = match free {
        true => (Icon::Attach, here.pal.accent),
        false => (Icon::Warning, here.pal.border),
    };
    let layer = LayerId::new(Order::Foreground, Id::new("drop a file"));
    let paint = ui.painter().clone().with_layer_id(layer);
    paint.rect_filled(whole, 0, Color32::from_black_alpha(150));
    let font = FontId::proportional(15.0);
    let words = line(ui, words, font, here.pal.text_bright, whole.width() - 80.0);
    let plate = vec2(words.size().x + 68.0, 52.0);
    let plate = Rect::from_center_size(whole.center(), plate);
    let edge = Stroke::new(1.0, edge);
    paint.rect(plate, 12, here.pal.card, edge, StrokeKind::Inside);
    let sign = Rect::from_center_size(plate.left_center() + vec2(28.0, 0.0), Vec2::splat(20.0));
    icons::paint_on(&paint, icon, sign, here.pal.text_bright);
    let left = plate.left_center() + vec2(48.0, -words.size().y / 2.0);
    paint.galley(left, words, here.pal.text_bright);
}

#[cfg(test)]
mod tests {
    use super::super::{
        mentions::Directory,
        tests::{counts, open, with_here},
    };
    use super::*;
    use crate::ui::testing::Bench;

    const MARK: &str = "Drop a file to attach it";
    const SEVERAL: &str = "A message takes one file. Drop to attach the first.";
    const FULL: &str = "Send or remove your file first";

    fn bench(chat: Conversation) -> Bench<Conversation> {
        let groups = counts(0);
        Bench::new(chat, move |ui, chat| {
            with_here(&groups[0], |here| {
                let names = Directory::of(here.names, here.group, here.me);
                let whole = ui.max_rect();
                chat.composer(ui, here, &names, 300.0);
                chat.takes_drops(ui, here, whole);
            });
        })
    }

    fn paints(bench: &Bench<Conversation>, words: &str) -> bool {
        bench.texts().iter().any(|(text, ..)| text == words)
    }

    #[test]
    fn a_dropped_file_goes_with_the_next_message() {
        let mut bench = bench(open());
        assert!(!paints(&bench, MARK));
        bench.dragged = 1;
        bench.step(vec![]);
        assert!(paints(&bench, MARK));
        bench.dragged = 2;
        bench.step(vec![]);
        assert!(paints(&bench, SEVERAL) && !paints(&bench, MARK));
        bench.dragged = 0;
        bench.dropped = vec!["Lake.webm", "second.png"];
        bench.step(vec![]);
        bench.step(vec![]);
        assert!(!paints(&bench, MARK));
        assert!(bench.has("Getting Lake.webm ready…"));
        assert_eq!(bench.focused(), "Message #chat");
        // There is no room for another one before this one is gone.
        bench.dragged = 1;
        bench.step(vec![]);
        assert!(paints(&bench, FULL) && !paints(&bench, MARK));
        bench.dragged = 0;
        bench.dropped = vec!["another.png"];
        bench.step(vec![]);
        bench.step(vec![]);
        assert!(bench.has("Getting Lake.webm ready…"));
        bench.click("Remove file");
        bench.step(vec![]);
        assert!(!bench.state.files.busy());
    }

    #[test]
    fn a_conversation_that_is_over_takes_nothing() {
        let mut chat = open();
        chat.access = Access::Archive;
        let mut bench = bench(chat);
        bench.dragged = 1;
        bench.dropped = vec!["Lake.webm"];
        bench.step(vec![]);
        assert!(!paints(&bench, MARK) && !bench.state.files.busy());
    }
}
