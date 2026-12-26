//! Clipboard pictures belong to the message box that received Paste. Nothing is
//! written to disk, and the upload only sees the bytes that were previewed.
use super::{Contents, Draft, Files, Outcome, aside, io};
use crate::{notice::in_front, ui::layer_open};
use arboard::ImageData;
use clarity_client::presence::MAX_FILE_BYTES;
use egui::{Context, Event, Key, Modifiers, Ui};
use image::{DynamicImage, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use std::path::{Path, PathBuf};

/// egui-winit consumes a paste key's press. It emits Paste for text, but for
/// pictures only the key release arrives, sometimes after Ctrl was released.
///
/// Ready waits for a shortcut. Modified remembers which release to expect.
/// Handled waits for the release after text or a press already seen. A release
/// ends the gesture. Losing the field resets it. No terminal state. One paste
/// can insert text or request a picture, never both.
#[derive(Default, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    #[default]
    Ready,
    Modified(Key),
    Handled,
}

fn shortcut(modifiers: Modifiers) -> Option<Key> {
    if modifiers.command_only() || modifiers == Modifiers::CTRL {
        Some(Key::V)
    } else if modifiers.shift_only() {
        Some(Key::Insert)
    } else {
        None
    }
}

impl Keys {
    fn step(&mut self, event: &Event) -> bool {
        match event {
            Event::ModifiersChanged(modifiers) if *self != Self::Handled => {
                if let Some(key) = shortcut(*modifiers) {
                    *self = Self::Modified(key);
                } else if modifiers.any() {
                    *self = Self::Ready;
                }
            }
            Event::Paste(text) => {
                *self = Self::Handled;
                return text.is_empty();
            }
            Event::Key {
                key: key @ (Key::V | Key::Insert | Key::Paste),
                modifiers,
                pressed,
                repeat,
                ..
            } => {
                let before = std::mem::take(self);
                if *pressed {
                    *self = Self::Handled;
                }
                return !*repeat
                    && before != Self::Handled
                    && (*key == Key::Paste
                        || shortcut(*modifiers) == Some(*key)
                        || (!pressed && modifiers.is_none() && before == Self::Modified(*key)));
            }
            Event::WindowFocused(false) | Event::PointerButton { .. } | Event::Key { .. } => {
                *self = Self::Ready
            }
            _ => {}
        }
        false
    }
}

impl Files {
    pub(in crate::groups::channel_chat) fn take_paste(&mut self, ui: &Ui, focused: bool) {
        if !focused
            || !ui.is_enabled()
            || self.busy()
            || !in_front(ui.ctx())
            || layer_open(ui.ctx())
        {
            self.paste_keys = Keys::Ready;
            return;
        }
        let mut asked = false;
        ui.input(|input| {
            for event in &input.events {
                asked |= self.paste_keys.step(event);
            }
        });
        if asked {
            self.upload.paste();
            ui.ctx().request_repaint();
        }
    }
}

const UNREADABLE: &str = "Can't paste this picture. Try copying it again.";
const TOO_LARGE: &str =
    "This picture is too large. Try a smaller screenshot or attach a file up to 4 MB.";

pub(super) async fn read(ctx: Context) -> Outcome<Option<Draft>> {
    aside(move || clipboard(&ctx)).await.ok_or(UNREADABLE)?
}

#[cfg(not(test))]
fn clipboard(ctx: &Context) -> Outcome<Option<Draft>> {
    let mut clipboard = arboard::Clipboard::new().map_err(|_| UNREADABLE)?;
    from_clipboard(ctx, clipboard.get_image(), || clipboard.get().file_list())
}

/// A test window has its own clipboard. Never read the user's.
#[cfg(test)]
fn clipboard(ctx: &Context) -> Outcome<Option<Draft>> {
    let copied = ctx.data_mut(|data| {
        data.remove_temp::<Option<ImageData<'static>>>(egui::Id::new("test clipboard"))
    });
    let empty = arboard::Error::ContentNotAvailable;
    from_clipboard(ctx, copied.flatten().ok_or(empty), || {
        Err(arboard::Error::ContentNotAvailable)
    })
}

#[cfg(test)]
impl Files {
    pub(in crate::groups::channel_chat) fn copy_picture(ctx: &Context, image: ImageData<'static>) {
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("test clipboard"), Some(image)));
    }
}

/// Check for a file selection only when there are no pixels. A failed read
/// must never silently substitute a different picture.
fn from_clipboard(
    ctx: &Context,
    pixels: Result<ImageData<'_>, arboard::Error>,
    files: impl FnOnce() -> Result<Vec<PathBuf>, arboard::Error>,
) -> Outcome<Option<Draft>> {
    match pixels {
        Ok(image) => return picture(ctx, image).map(Some),
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(_) => return Err(UNREADABLE),
    }
    match files() {
        Ok(paths) => paths
            .first()
            .map_or(Ok(None), |path| copied_file(ctx, path)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(_) => Err(UNREADABLE),
    }
}

/// File managers can put a file selection on the clipboard. Never follow a
/// path from pasted text.
fn copied_file(ctx: &Context, path: &Path) -> Outcome<Option<Draft>> {
    if !path.is_absolute() {
        return Ok(None);
    }
    #[cfg(windows)]
    {
        // A clipboard entry must not cause a connection to a UNC share.
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return Ok(None);
        };
        if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
            return Ok(None);
        }
    }
    let Ok(format @ (image::ImageFormat::Png | image::ImageFormat::Jpeg)) =
        image::ImageFormat::from_path(path)
    else {
        return Ok(None);
    };
    let mut file =
        io::read(path).map_err(|()| "Can't read this picture. Choose a PNG or JPEG up to 4 MB.")?;
    let Contents::File { bytes, .. } = &file.contents else {
        return Err(UNREADABLE);
    };
    if image::guess_format(bytes).ok() != Some(format) {
        return Err(UNREADABLE);
    }
    let (small, _) = io::original(bytes, 112, egui::Vec2::splat(112.0)).map_err(|()| UNREADABLE)?;
    file.picture = Some(ctx.load_texture("pasted image", small, egui::TextureOptions::LINEAR));
    Ok(Some(file))
}

fn picture(ctx: &Context, image: ImageData<'_>) -> Outcome<Draft> {
    let width = u32::try_from(image.width).map_err(|_| TOO_LARGE)?;
    let height = u32::try_from(image.height).map_err(|_| TOO_LARGE)?;
    let pixels = u64::from(width) * u64::from(height);
    if width > io::LONGEST || height > io::LONGEST || pixels > io::PIXELS {
        return Err(TOO_LARGE);
    }
    if pixels == 0 || image.bytes.len() != pixels as usize * 4 {
        return Err(UNREADABLE);
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&image.bytes, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|_| UNREADABLE)?;
    if png.len() > MAX_FILE_BYTES {
        return Err(TOO_LARGE);
    }
    let rgba = RgbaImage::from_raw(width, height, image.bytes.into_owned()).ok_or(UNREADABLE)?;
    let small = DynamicImage::ImageRgba8(rgba)
        .thumbnail(width.min(112), height.min(80))
        .into_rgba8();
    let size = [small.width() as usize, small.height() as usize];
    let preview = egui::ColorImage::from_rgba_unmultiplied(size, &small);
    let mut draft = Draft::new(Contents::File {
        name: "Pasted image.png".into(),
        bytes: png.into(),
    });
    draft.picture = Some(ctx.load_texture("pasted image", preview, egui::TextureOptions::LINEAR));
    Ok(draft)
}

#[cfg(test)]
mod tests {
    use super::super::{Upload, Work};
    use super::*;
    use crate::groups::channel_chat::{
        Access, Chats, Conversation, State,
        mentions::Directory,
        tests::{counts, open, with_here},
    };
    use crate::ui::testing::Bench;

    fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
        Event::Key {
            key,
            modifiers,
            pressed,
            repeat: false,
            physical_key: None,
        }
    }

    #[test]
    fn paste_works_when_winit_swallows_the_press_and_either_key_comes_up_first() {
        for (button, modifiers) in [
            (Key::V, Modifiers::COMMAND),
            (Key::Insert, Modifiers::SHIFT),
        ] {
            let mut keys = Keys::Ready;
            let release = key(button, modifiers, false);
            assert!(keys.step(&release));
            assert!(!keys.step(&Event::ModifiersChanged(modifiers)));
            assert_eq!(keys, Keys::Modified(button));
            assert!(!keys.step(&Event::ModifiersChanged(Modifiers::NONE)));
            assert!(keys.step(&key(button, Modifiers::NONE, false)));
            assert_eq!(keys, Keys::Ready);
            // Text already went to the field, possibly a frame earlier.
            assert!(!keys.step(&Event::ModifiersChanged(modifiers)));
            assert!(!keys.step(&Event::Paste("text".into())));
            assert_eq!(keys, Keys::Handled);
            assert!(!keys.step(&release));
            assert_eq!(keys, Keys::Ready);
            assert!(keys.step(&key(button, modifiers, true)));
            assert!(!keys.step(&release));
        }
        let mut keys = Keys::Ready;
        assert!(keys.step(&key(Key::Paste, Modifiers::NONE, false)));
        assert!(!keys.step(&Event::ModifiersChanged(Modifiers::COMMAND)));
        assert!(!keys.step(&Event::WindowFocused(false)));
        assert!(!keys.step(&key(Key::V, Modifiers::NONE, false)));
        assert!(!keys.step(&key(Key::V, Modifiers::NONE, true)));
        // Pressing Ctrl after typing "v" must not turn the letter into a paste.
        assert!(!keys.step(&Event::ModifiersChanged(Modifiers::COMMAND)));
        assert!(!keys.step(&key(Key::V, Modifiers::COMMAND, false)));
        assert!(keys.step(&Event::Paste(String::new())));
        assert!(!keys.step(&key(Key::V, Modifiers::COMMAND, false)));
    }

    fn sample() -> ImageData<'static> {
        ImageData {
            width: 2,
            height: 1,
            bytes: vec![3, 8, 15, 255, 32, 42, 120, 82].into(),
        }
    }

    #[test]
    fn pasted_pixels_and_transparency_survive_as_a_png_with_a_small_preview() {
        let ctx = Context::default();
        let file = picture(&ctx, sample()).unwrap();
        assert_eq!(file.name(), "Pasted image.png");
        assert_eq!(file.picture.unwrap().size(), [2, 1]);
        let Contents::File { bytes, .. } = file.contents else {
            panic!()
        };
        let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(decoded.to_rgba8().into_raw(), sample().bytes.as_ref());
        let wider = ImageData {
            width: 800,
            height: 400,
            bytes: vec![255; 800 * 400 * 4].into(),
        };
        let file = picture(&ctx, wider).unwrap();
        assert_eq!(file.picture.unwrap().size(), [112, 56]);
    }

    #[test]
    fn malformed_and_oversize_clipboard_images_are_refused_before_encoding() {
        for (width, height, why) in [
            (0, 1, UNREADABLE),
            (1, 1, UNREADABLE),
            (3, 1, UNREADABLE),
            (8193, 1, TOO_LARGE),
            (4000, 3200, TOO_LARGE),
            (1, usize::MAX, TOO_LARGE),
        ] {
            let image = ImageData {
                width,
                height,
                ..sample()
            };
            assert_eq!(picture(&Context::default(), image).err(), Some(why));
        }
    }

    #[test]
    fn a_png_larger_than_the_file_limit_is_refused_even_if_the_dimensions_fit() {
        // A flat picture of this size would be well below the byte limit.
        let mut seed = 42u32;
        let bytes = (0..1100 * 1024 * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        let image = ImageData {
            width: 1100,
            height: 1024,
            bytes: bytes.into(),
        };
        assert_eq!(picture(&Context::default(), image).err(), Some(TOO_LARGE));
    }

    #[test]
    fn empty_and_unreadable_clipboards_are_distinct_and_pixels_win_over_files() {
        use arboard::Error::{ContentNotAvailable, ConversionFailure};
        let ctx = Context::default();
        let empty = || Err(ContentNotAvailable);
        let never = || panic!("must not look for a file");
        assert!(from_clipboard(&ctx, Ok(sample()), never).unwrap().is_some());
        assert_eq!(
            from_clipboard(&ctx, Err(ConversionFailure), never).err(),
            Some(UNREADABLE)
        );
        assert!(
            from_clipboard(&ctx, Err(ContentNotAvailable), empty)
                .unwrap()
                .is_none()
        );
        assert!(
            from_clipboard(&ctx, Err(ContentNotAvailable), || Ok(vec![]))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            from_clipboard(&ctx, Err(ContentNotAvailable), || Err(ConversionFailure)).err(),
            Some(UNREADABLE)
        );
    }

    #[test]
    fn an_image_copied_in_a_file_manager_keeps_the_original_bytes_and_a_preview() {
        let ctx = Context::default();
        let name = format!("{}-10.20.30.jpg", uuid::Uuid::new_v4());
        let path = std::env::temp_dir().join(name);
        let mut bytes = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(320, 200)
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        std::fs::write(&path, bytes.get_ref()).unwrap();
        let file = from_clipboard(&ctx, Err(arboard::Error::ContentNotAvailable), || {
            Ok(vec![path.clone()])
        })
        .unwrap()
        .unwrap();
        std::fs::write(&path, b"changed").unwrap();
        assert_eq!(copied_file(&ctx, &path).err(), Some(UNREADABLE));
        std::fs::remove_file(&path).unwrap();
        assert!(file.name().ends_with("10_20_30.jpg"));
        assert_eq!(file.picture.unwrap().size(), [112, 70]);
        assert!(
            matches!(file.contents, Contents::File { bytes: data, .. } if *data == **bytes.get_ref())
        );
        for ignored in [
            Path::new("relative.png"),
            &path.with_extension("txt"),
            Path::new(r"\\other\share\image.png"),
        ] {
            assert!(copied_file(&ctx, ignored).unwrap().is_none());
        }
    }

    #[test]
    fn only_an_empty_place_takes_a_paste_and_removing_it_retires_its_worker() {
        let mut upload = Upload::Idle;
        upload.paste();
        assert!(matches!(upload, Upload::Pasting(Work::Due)));
        upload.pasted(Ok(None));
        assert!(matches!(upload, Upload::Idle));
        upload.paste();
        upload.pasted(Err(UNREADABLE));
        assert!(matches!(&upload, Upload::Refused(why) if why == UNREADABLE));
        upload.paste();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let Upload::Pasting(work) = &mut upload else {
            panic!()
        };
        *work = Work::Running(rx);
        upload.paste();
        upload.pick(None);
        assert!(!tx.is_closed());
        assert!(upload.remove().is_none() && tx.is_closed());
        upload.pasted(Err(UNREADABLE));
        assert!(matches!(upload, Upload::Idle));
        upload.paste();
        upload.pasted(Ok(Some(picture(&Context::default(), sample()).unwrap())));
        upload.paste();
        assert!(matches!(upload, Upload::Chosen(_)));
        upload.send("look".into(), None);
        upload.paste();
        assert!(matches!(upload, Upload::Sending(..)));
        assert!(!upload.sent(Err(clarity_protocol::GroupError::Unavailable)));
        upload.paste();
        assert!(matches!(upload, Upload::Failed(..)));
    }

    #[test]
    fn a_picture_ready_after_switching_chats_belongs_only_to_the_original_draft() {
        let mut chats = Chats::default();
        chats.open("group", "first", Access::Writable);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let first = chats.open.as_mut().unwrap();
        first.files.upload = Upload::Pasting(Work::Running(rx));
        first.draft = "Here you go".into();
        chats.open("group", "second", Access::Writable);
        let file = picture(&Context::default(), sample()).unwrap();
        let nonce = file.nonce.clone();
        assert!(tx.send(Ok(Some(file))).is_ok());
        for chat in chats.all() {
            chat.files.poll(&chat.state);
        }
        assert!(!chats.has_draft("group", "second"));
        assert!(chats.has_draft("group", "first"));
        chats.open("group", "first", Access::Writable);
        let first = chats.open.as_mut().unwrap();
        assert_eq!(first.draft, "Here you go");
        assert!(first.files.chose(&nonce));

        let (tx, rx) = tokio::sync::oneshot::channel();
        first.files.upload = Upload::Pasting(Work::Running(rx));
        first
            .files
            .poll(&State::Denied(clarity_protocol::GroupError::Forbidden));
        assert!(tx.is_closed() && !first.files.busy());
    }

    fn composer() -> Bench<Conversation> {
        let groups = counts(0);
        let mut bench = Bench::new(open(), move |ui, chat| {
            with_here(&groups[0], |here| {
                let names = Directory::of(here.names, here.group, here.me);
                chat.composer(ui, here, &names, 300.0);
            });
        });
        bench.focus("Message #chat");
        bench
    }

    #[test]
    fn only_a_paste_in_the_focused_message_box_can_attach_a_picture() {
        let mut bench = composer();
        let release = || key(Key::V, Modifiers::COMMAND, false);
        bench.step(vec![Event::Paste("ordinary text".into())]);
        bench.step(vec![release()]);
        assert_eq!(bench.state.draft, "ordinary text");
        assert!(!bench.state.files.busy());
        bench.focus("Attach a file");
        bench.step(vec![release()]);
        assert!(!bench.state.files.busy());
        bench.focus("Message #chat");
        bench.in_front = false;
        bench.step(vec![release()]);
        assert!(!bench.state.files.busy());
        bench.in_front = true;
        bench.hidden = true;
        bench.step(vec![release()]);
        assert!(!bench.state.files.busy());
        bench.hidden = false;
        bench.step(vec![release()]);
        assert!(bench.state.files.pasting());
        bench.key(Key::Enter);
        assert_eq!(bench.state.draft, "ordinary text");
        assert!(bench.state.outbox.is_empty());
        bench.click("Remove file");
        assert!(!bench.state.files.busy());
    }

    #[tokio::test]
    async fn a_pasted_picture_waits_for_send_with_or_without_a_caption() {
        for caption in ["", "Here it is"] {
            let mut bench = composer();
            bench.write(caption);
            Files::copy_picture(&bench.ctx, sample());
            bench.step(vec![key(Key::V, Modifiers::COMMAND, false)]);
            let files = &mut bench.state.files;
            assert!(files.pasting());
            files.upload.pasted(read(bench.ctx.clone()).await);
            let nonce = files.chosen().unwrap().nonce.clone();
            bench.keys(Modifiers::COMMAND, Key::V);
            assert!(bench.state.files.chose(&nonce));
            assert_eq!(bench.state.draft, caption);
            assert!(bench.has("Remove file") && bench.has("Send"));
            assert_eq!(bench.focused(), "Message #chat");
            bench.key(Key::Enter);
            assert_eq!(bench.state.files.caption(), Some(caption));
            assert!(bench.state.draft.is_empty() && bench.state.outbox.is_empty());
        }
    }
}
