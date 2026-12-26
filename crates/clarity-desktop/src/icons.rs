//! The one icon set.
//!
//! Every icon is a file in `assets/icons`, which the web client uses too: a 24 by 24 grid with a
//! 1.8 stroke, drawn in white and tinted where it is used. To add one, put the file there and add a
//! line below. A test fails when the two lists differ.

// The gallery shows every icon. Release builds leave it out, and with it the icons that no screen
// needs yet.
#![cfg_attr(not(debug_assertions), allow(dead_code))]

use egui::{Color32, Painter, Pos2, Rect, Response, Sense, Ui, Vec2, load::TexturePoll};

macro_rules! icons {
    ($($icon:ident $file:literal)+) => {
        /// Named after its file, in PascalCase.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($icon,)+
        }

        impl Icon {
            pub const ALL: &'static [Self] = &[$(Self::$icon,)+];

            /// The file name without its extension.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$icon => $file,)+
                }
            }

            pub fn source(self) -> egui::ImageSource<'static> {
                match self {
                    $(Self::$icon => {
                        egui::include_image!(concat!("../assets/icons/", $file, ".svg"))
                    })+
                }
            }
        }
    };
}

icons! {
    AddReaction "add-reaction"
    Archive "archive"
    ArrowDown "arrow-down"
    ArrowLeft "arrow-left"
    ArrowUp "arrow-up"
    At "at"
    Attach "attach"
    Ban "ban"
    Bell "bell"
    BellOff "bell-off"
    Bolt "bolt"
    Chat "chat"
    Check "check"
    ChevronDown "chevron-down"
    ChevronRight "chevron-right"
    Clock "clock"
    Close "close"
    Collapse "collapse"
    Copy "copy"
    Crown "crown"
    Device "device"
    Download "download"
    EmojiActivities "emoji-activities"
    EmojiFlags "emoji-flags"
    EmojiFood "emoji-food"
    EmojiNature "emoji-nature"
    EmojiObjects "emoji-objects"
    EmojiPeople "emoji-people"
    EmojiSmileys "emoji-smileys"
    EmojiSymbols "emoji-symbols"
    EmojiTravel "emoji-travel"
    Expand "expand"
    Eye "eye"
    EyeOff "eye-off"
    File "file"
    Fit "fit"
    Gif "gif"
    Hash "hash"
    Headphones "headphones"
    HeadphonesOff "headphones-off"
    Home "home"
    Image "image"
    Info "info"
    Key "key"
    Leave "leave"
    LeaveCall "leave-call"
    Link "link"
    Lock "lock"
    Mic "mic"
    MicOff "mic-off"
    Monitor "monitor"
    More "more"
    Pause "pause"
    Pencil "pencil"
    People "people"
    Person "person"
    PersonAdd "person-add"
    PersonRemove "person-remove"
    Phone "phone"
    PictureInPicture "picture-in-picture"
    Pin "pin"
    Play "play"
    Plus "plus"
    Pointer "pointer"
    Popout "popout"
    Refresh "refresh"
    Reply "reply"
    Search "search"
    Send "send"
    Server "server"
    Settings "settings"
    ShareScreen "share-screen"
    Shield "shield"
    SidePanel "side-panel"
    Signal "signal"
    Smile "smile"
    Speaker "speaker"
    SpeakerOff "speaker-off"
    Star "star"
    StarFilled "star-filled"
    Stop "stop"
    StopShare "stop-share"
    Theatre "theatre"
    Trash "trash"
    Video "video"
    Warning "warning"
    Window "window"
}

/// Paint into a rect without allocating or sensing. For hand-painted rows.
pub fn paint(ui: &Ui, icon: Icon, rect: Rect, color: Color32) {
    egui::Image::new(icon.source())
        .tint(color)
        .paint_at(ui, rect);
}

/// The same with a painter of its own, such as one that fades.
pub fn paint_on(painter: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let image = egui::Image::new(icon.source());
    // It is there from the next frame on if it is not yet.
    if let Ok(TexturePoll::Ready { texture }) = image.load_for_size(painter.ctx(), rect.size()) {
        let all = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
        painter.image(texture.id, rect, all, color);
    }
}

/// Allocate and paint a decorative icon.
pub fn show(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui, icon, rect, color);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn files() -> BTreeSet<String> {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
        std::fs::read_dir(folder)
            .expect("the icon folder")
            .map(|entry| entry.expect("an icon file").path())
            .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn every_icon_file_has_one_variant_named_after_it() {
        let names: BTreeSet<_> = Icon::ALL
            .iter()
            .map(|icon| icon.name().to_owned())
            .collect();
        assert_eq!(names, files());
        assert_eq!(names.len(), Icon::ALL.len(), "no icon is listed twice");
        for icon in Icon::ALL {
            let pascal: String = icon
                .name()
                .split('-')
                .map(|word| word[..1].to_ascii_uppercase() + &word[1..])
                .collect();
            assert_eq!(format!("{icon:?}"), pascal);
        }
    }

    #[test]
    fn every_icon_is_drawn_on_the_shared_grid() {
        for icon in Icon::ALL {
            let egui::ImageSource::Bytes { bytes, .. } = icon.source() else {
                panic!("{icon:?} is not embedded");
            };
            let svg = std::str::from_utf8(&bytes).expect("an svg file");
            for rule in [
                r#"viewBox="0 0 24 24""#,
                r#"stroke="white""#,
                r#"stroke-width="1.8""#,
            ] {
                assert!(svg.contains(rule), "{icon:?} lacks {rule}");
            }
        }
    }

    #[test]
    fn a_decorative_icon_takes_its_size_and_no_input() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut taken = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            taken = Some(show(ui, Icon::Mic, 18.0, Color32::RED));
        });
        let response = taken.unwrap();
        assert_eq!(response.rect.size(), Vec2::splat(18.0));
        assert!(!response.sense.interactive() && !response.sense.is_focusable());
        assert!(
            !output.textures_delta.set.is_empty(),
            "the drawing was rasterized"
        );
        // Nothing here draws them, and egui insists that someone does.
        output.textures_delta.clear();
    }
}
