//! The plugin in a window of its own, with a font that is made here. So it works the same on every
//! computer, also on one without an emoji font.

use egui::{
    RawInput, TextEdit, TextureId, Ui, ViewportBuilder, ViewportInfo, epaint::ClippedShape, pos2,
    text::CCursor, text_selection::CCursorRange,
};

use super::*;

/// The chars from 😀 to 🙏.
const FACES: std::ops::RangeInclusive<u32> = 0x1F600..=0x1F64F;

/// An emoji font as Google makes it, in which every glyph is a PNG. Each of these is a red square, 109
/// pixels to an em, with an edge that is see-through.
pub(super) fn font_of_pictures() -> Vec<u8> {
    font_with(vec![])
}

/// The same font with something wrong. 😁 consists of a color that is not there, and one byte of the
/// picture of 😂 is another one.
pub(super) fn damaged_font() -> Vec<u8> {
    // One glyph of one layer, which takes the tenth color of none.
    let glyph = (0x1F601 - FACES.start() + 1) as u8;
    let start = [0, 0, 0, 1, 0, 0, 0, 14, 0, 0, 0, 20, 0, 1];
    let layers = [&start[..], &[0, glyph, 0, 0, 0, 1, 0, 1, 0, 9]].concat();
    let colors = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 14, 0, 0];
    let mut font = font_with(vec![(*b"COLR", layers), (*b"CPAL", colors)]);
    spoil(&mut font, 2);
    font
}

/// Changes one byte in the picture of this face.
pub(super) fn spoil(font: &mut [u8], face: usize) {
    let parts = font.windows(4).enumerate();
    let mut pictures = parts.filter(|(_, part)| *part == b"\x89PNG");
    let (at, _) = pictures.nth(face).expect("a picture");
    font[at + 60] ^= 1;
}

fn font_with(others: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    let (first, last) = (*FACES.start(), *FACES.end());
    let count = (last - first + 1) as u16;
    let mut tables = others;
    let mut table = |name: &[u8; 4], parts: &[&[u8]]| tables.push((*name, parts.concat()));

    let mut picture = vec![];
    let mut encoder = png::Encoder::new(&mut picture, 136, 128);
    encoder.set_color(png::ColorType::Rgba);
    let pixels = (0..128 * 136).flat_map(|at| {
        let (x, y) = (at % 136, at / 136);
        let inside = (8..128).contains(&x) && (4..124).contains(&y);
        if inside { [255, 0, 0, 255] } else { [0; 4] }
    });
    let pixels: Vec<u8> = pixels.collect();
    let mut writer = encoder.write_header().expect("a picture");
    writer.write_image_data(&pixels).expect("a picture");
    writer.finish().expect("a picture");

    // Height, width, from the left, above the line, and the room it takes.
    let mut glyph = vec![128, 136, 0, 101, 136];
    glyph.extend((picture.len() as u32).to_be_bytes());
    glyph.extend(picture);
    let ends = (0..=u32::from(count)).flat_map(|i| (i * glyph.len() as u32).to_be_bytes());
    let ends: Vec<u8> = ends.collect();

    let be16 = |values: &[u16]| {
        values
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect::<Vec<_>>()
    };
    let be32 = |values: &[u32]| {
        values
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect::<Vec<_>>()
    };
    table(b"CBDT", &[&be16(&[3, 0]), &glyph.repeat(count.into())]);
    let subtable = [be16(&[1, 17]), be32(&[4]), ends].concat();
    let line = [101, -27_i8 as u8, 136, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    table(
        b"CBLC",
        &[
            &be16(&[3, 0]),
            &be32(&[1, 56, 8 + subtable.len() as u32, 1, 0]),
            &line,
            &line,
            &be16(&[1, count]),
            &[109, 109, 32, 1],
            &be16(&[1, count]),
            &be32(&[8]),
            &subtable,
        ],
    );
    let group = [first, last, 1];
    table(
        b"cmap",
        &[
            &be16(&[0, 1, 3, 10]),
            &be32(&[12]),
            &be16(&[12, 0]),
            &be32(&[28, 0, 1]),
            &be32(&group),
        ],
    );
    let mut head = vec![0; 54];
    head[1] = 1;
    head[12..16].copy_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
    head[18..20].copy_from_slice(&2048_u16.to_be_bytes());
    table(b"head", &[&head]);
    let mut hhea = vec![0; 36];
    hhea[1] = 1;
    hhea[4..8].copy_from_slice(&be16(&[1900, -500_i16 as u16]));
    hhea[34..].copy_from_slice(&1_u16.to_be_bytes());
    table(b"hhea", &[&hhea]);
    // All are as wide as the first.
    table(
        b"hmtx",
        &[&be16(&[2550, 0]), &vec![0; 2 * usize::from(count)]],
    );
    table(b"maxp", &[&be32(&[0x5000]), &be16(&[count + 1])]);

    tables.sort();
    let mut font = be32(&[0x0001_0000]);
    font.extend(be16(&[tables.len() as u16, 0, 0, 0]));
    let mut at = font.len() + 16 * tables.len();
    for (name, data) in &tables {
        font.extend(name);
        font.extend(be32(&[0, at as u32, data.len() as u32]));
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        font.extend(data);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    font
}

/// A window with the fonts of the app and this emoji font, and with time for all pictures.
fn window(font: SystemFont) -> Context {
    slow_window(font, Duration::from_secs(60))
}

/// One that draws for so long in a pass.
fn slow_window(font: SystemFont, time: Duration) -> Context {
    let ctx = Context::default();
    crate::theme::install_fonts(&ctx);
    ctx.add_plugin(ColorEmoji::new(Arc::new(Mutex::new(font)), time));
    ctx
}

fn ready() -> SystemFont {
    Font::read(font_of_pictures()).into()
}

/// So many different emoji that this font has.
fn faces(count: usize) -> impl Iterator<Item = String> {
    let faces = FACES.filter_map(char::from_u32);
    faces.map(String::from).take(count)
}

/// The corners of the changed parts of each texture. None is all of it.
type Changes = HashMap<TextureId, Vec<Option<[usize; 2]>>>;

fn draw(ctx: &Context, add: impl FnMut(&mut Ui)) -> (Vec<ClippedShape>, Changes) {
    painted(ctx.run_ui(RawInput::default(), add))
}

fn painted(mut output: FullOutput) -> (Vec<ClippedShape>, Changes) {
    let changes = output.textures_delta.set.iter();
    let changes = changes.map(|(id, parts)| (*id, parts.iter().map(|part| part.pos).collect()));
    let changes = changes.collect();
    output.textures_delta.clear();
    (output.shapes, changes)
}

/// The shapes, without the lists that they are in.
fn flat(shapes: &[ClippedShape]) -> Vec<&Shape> {
    fn walk<'a>(shape: &'a Shape, all: &mut Vec<&'a Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, all)),
            shape => all.push(shape),
        }
    }
    let mut all = vec![];
    shapes.iter().for_each(|shape| walk(&shape.shape, &mut all));
    all
}

/// How many parts of a text can be seen: its glyphs, and what is selected.
pub(super) fn visible(galley: &Galley) -> usize {
    let meshes = galley.rows.iter().map(|row| &row.visuals.mesh);
    let parts = meshes.flat_map(|mesh| mesh.vertices.as_chunks().0);
    let seen = parts.filter(|[first, .., last]: &&[_; 4]| first.pos != last.pos);
    seen.count()
}

fn galleys(shapes: &[ClippedShape]) -> Vec<Arc<Galley>> {
    let texts = flat(shapes).into_iter().filter_map(|shape| match shape {
        Shape::Text(text) => Some(Arc::clone(&text.galley)),
        _ => None,
    });
    texts.collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Laid {
    sheet: TextureId,
    square: Rect,
    tint: Color32,
}

/// The pictures that lie over text.
fn pictures(shapes: &[ClippedShape]) -> Vec<Laid> {
    let pictures = flat(shapes).into_iter().filter_map(|shape| match shape {
        Shape::Mesh(mesh) => Some(Laid {
            sheet: mesh.texture_id,
            square: mesh.calc_bounds(),
            tint: mesh.vertices[0].color,
        }),
        _ => None,
    });
    pictures.collect()
}

#[test]
fn an_emoji_is_a_picture_from_its_first_frame_on() {
    let (shapes, changes) = draw(&window(ready()), |ui| _ = ui.label("Hello 😀"));
    let [picture] = pictures(&shapes)[..] else {
        panic!("{shapes:?}");
    };
    assert_eq!(picture.tint, Color32::from_white_alpha(picture.tint.a()));
    // First the empty sheet, then the picture on it.
    assert_eq!(changes[&picture.sheet], [None, Some([0, 0])]);
}

#[test]
fn everything_else_is_painted_as_before() {
    let others = |ui: &mut Ui| {
        for text in [
            "Plain words",
            "“Tomás” is here…",
            "♥ © ™ ☺ 1 #",
            "漢字",
            "👩‍🚀 🇩🇪",
        ] {
            ui.label(text);
        }
        let white = Color32::WHITE;
        let turned = ui
            .painter()
            .layout_no_wrap("😀".into(), Default::default(), white);
        let turned = TextShape::new(pos2(50.0, 90.0), turned, white).with_angle(0.1);
        ui.painter().add(turned);
    };
    let before = draw(&window(SystemFont::Missing), others).0;
    assert_eq!(draw(&window(ready()), others).0, before);
}

#[test]
fn emoji_keep_one_color_without_a_font() {
    let hello = |ui: &mut Ui| _ = ui.label("Hello 😀");
    let plain = Context::default();
    crate::theme::install_fonts(&plain);
    let before = draw(&plain, hello).0;
    for (font, answered) in [(SystemFont::Reading, false), (None.into(), true)] {
        let ctx = window(font);
        assert_eq!(draw(&ctx, hello).0, before);
        assert_eq!(settled(&ctx), answered);
    }
}

/// Without any time left each pass still draws one, also when that is one that the font lacks.
#[test]
fn many_new_emoji_come_over_some_frames_and_then_it_rests() {
    let ctx = slow_window(ready(), Duration::ZERO);
    let frame = || {
        let all = |ui: &mut Ui| faces(3).for_each(|face| _ = ui.label(format!("{face} 🍕")));
        pictures(&draw(&ctx, all).0).len()
    };
    for (seen, last) in [(1, false), (1, false), (2, false), (3, true)] {
        assert_eq!(frame(), seen);
        assert_eq!(settled(&ctx), last);
        assert!(last || ctx.has_requested_repaint());
    }
    // egui wants some frames of its own at first.
    for _ in 0..5 {
        frame();
    }
    assert!(!ctx.has_requested_repaint());
}

#[test]
fn a_text_is_looked_at_once_while_it_is_shown() {
    let ctx = window(ready());
    let galley = |text: &str| galleys(&draw(&ctx, |ui| _ = ui.label(text)).0).remove(0);
    let first = galley("Hello 😀");
    assert!(Arc::ptr_eq(&first, &galley("Hello 😀")));
    let kept = || ctx.with_plugin(|emoji: &mut ColorEmoji| emoji.pictures.texts.len());
    // Also what has no picture here.
    for text in ["Hello 😀", "漢字", "🇩🇪"] {
        for _ in 0..3 {
            galley(text);
        }
        assert_eq!(kept(), Some(1), "{text}");
    }
    for _ in 0..3 {
        galley("Bye");
    }
    assert_eq!(kept(), Some(0));
}

#[test]
fn pictures_fade_with_what_they_stand_in() {
    let (shapes, _) = draw(&window(ready()), |ui| {
        ui.visuals_mut().override_text_color = Some(Color32::WHITE);
        ui.label("😀");
        ui.set_opacity(0.5);
        ui.label("😀");
    });
    let tints: Vec<_> = pictures(&shapes)
        .iter()
        .map(|picture| picture.tint)
        .collect();
    assert_eq!(tints, [255, 128].map(Color32::from_white_alpha));
}

#[test]
fn a_selection_lies_below_the_pictures() {
    let ctx = window(ready());
    let id = Id::new("field");
    let field = |select: bool| {
        let (shapes, _) = draw(&ctx, |ui| {
            if select {
                let mut state = TextEdit::load_state(ui, id).expect("a field");
                let all = CCursorRange::two(CCursor::new(0), CCursor::new(8));
                state.cursor.set_char_range(Some(all));
                state.store(ui, id);
                ui.memory_mut(|memory| memory.request_focus(id));
            }
            ui.add(TextEdit::singleline(&mut "Hello 😀!").id(id));
        });
        shapes
    };
    let before = field(false);
    assert_eq!(visible(&galleys(&before)[0]), "Hello!".len());
    field(true);
    let after = field(false);
    assert_eq!(visible(&galleys(&after)[0]), "Hello!".len() + 1);
    assert_eq!(pictures(&after), pictures(&before));
}

/// One of them makes a library panic, and nothing comes of the other one.
#[test]
fn damaged_emoji_keep_one_color_and_the_others_have_their_pictures() {
    let ctx = window(Font::read(damaged_font()).into());
    for _ in 0..2 {
        let (shapes, _) = draw(&ctx, |ui| _ = ui.label("😀 😁 😂 😃"));
        assert_eq!(pictures(&shapes).len(), 2);
        assert_eq!(visible(&galleys(&shapes)[0]), 2);
        assert!(settled(&ctx));
    }
}

/// egui deletes one char at a time, so most of the way an emoji is not a whole one.
#[test]
fn what_is_left_of_an_emoji_while_it_is_deleted_has_a_picture() {
    let ctx = window(ready());
    let many = format!("😀{}", "\u{200D}".repeat(500));
    for text in ["😀\u{200D}", "😀\u{200D} 😁", "😀\u{200D}…", &many] {
        let (shapes, _) = draw(&ctx, |ui| _ = ui.label(text));
        assert_eq!(
            pictures(&shapes).len(),
            faces(2).filter(|face| text.contains(face)).count()
        );
    }
}

/// What the main window and one beside it paint. The other one is on a display with smaller pixels.
fn draw_two(
    ctx: &Context,
    main: ViewportInfo,
    here: &str,
    there: &str,
) -> [(Vec<ClippedShape>, Changes); 2] {
    use std::{cell::RefCell, rc::Rc};
    let seen = Rc::new(RefCell::new(None));
    let beside = Rc::clone(&seen);
    ctx.set_embed_viewports(false);
    Context::set_immediate_viewport_renderer(move |ctx, mut window| {
        let mut input = RawInput {
            viewport_id: window.ids.this,
            ..Default::default()
        };
        let info = ViewportInfo {
            parent: Some(window.ids.parent),
            native_pixels_per_point: Some(2.0),
            ..Default::default()
        };
        input.viewports.insert(window.ids.this, info);
        let output = ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui));
        *beside.borrow_mut() = Some(painted(output));
    });
    let mut input = RawInput::default();
    input.viewports.insert(ViewportId::ROOT, main);
    let main = painted(ctx.run_ui(input, |ui| {
        ui.label(here);
        let id = ViewportId::from_hash_of("there");
        let builder = ViewportBuilder::default();
        ui.show_viewport_immediate(id, builder, |ui, _| _ = ui.label(there));
    }));
    [main, seen.take().expect("a window")]
}

#[test]
fn a_window_of_its_own_has_its_own_pictures() {
    let ctx = window(ready());
    let both = draw_two(&ctx, Default::default(), "Here 😀", "There 😀");
    let [here, there] = both.map(|(shapes, changes)| {
        let picture = pictures(&shapes)[0];
        assert!(changes.contains_key(&picture.sheet));
        picture
    });
    // In as many pixels as each display has.
    assert_eq!(here.square.width(), 17.0);
    assert_eq!(there.square.width(), 33.0 / 2.0);
}

/// eframe runs the pass of a hidden window for the one beside it, but keeps its textures back.
#[test]
fn a_hidden_window_keeps_no_picture_from_the_one_beside_it() {
    let ctx = window(ready());
    let hidden = ViewportInfo {
        minimized: Some(true),
        ..Default::default()
    };
    let [(here, _), _] = draw_two(&ctx, hidden.clone(), "😀", "");
    assert!(pictures(&here).is_empty());
    let [_, (there, changes)] = draw_two(&ctx, hidden, "😀", "😀");
    assert_eq!(changes[&pictures(&there)[0].sheet], [None, Some([0, 0])]);
    let [(here, _), _] = draw_two(&ctx, Default::default(), "😀", "😀");
    assert_eq!(pictures(&here).len(), 1);
}

/// But for one that is smaller than a pixel.
#[test]
fn text_of_any_size_has_pictures() {
    let ctx = window(ready());
    for (size, count) in [(0.3, 0), (1.0, 1), (4.0, 1), (190.0, 1), (900.0, 1)] {
        let text = egui::RichText::new("😀").size(size);
        let shapes = draw(&ctx, |ui| _ = ui.label(text.clone())).0;
        let pictures = pictures(&shapes);
        assert_eq!(pictures.len(), count, "{size}");
        for picture in pictures {
            let width = picture.square.width();
            assert!((width - 1.27 * size).abs() < 1.0, "{width} for {size}");
        }
    }
}

/// As in a window that is painted much more rarely than another one.
#[test]
fn a_text_finds_its_pictures_again_after_their_sheet_started_over() {
    let ctx = window(ready());
    let font = Font::read(font_of_pictures()).expect("a font");
    let mut pictures = Pictures {
        time: Duration::from_secs(60),
        ..Default::default()
    };
    let galley = galleys(&draw(&window(SystemFont::Missing), |ui| _ = ui.label("😀")).0).remove(0);
    let lay_over = |pictures: &mut Pictures| {
        let mut text = TextShape::new(pos2(0.0, 0.0), Arc::clone(&galley), Color32::WHITE);
        pictures.begin_pass();
        let shapes = pictures.lay_over(&ctx, &font, &mut text);
        pictures.end_pass();
        shapes.len()
    };
    assert_eq!(lay_over(&mut pictures), 1);
    // Others take all the room there is, and are needed all the time.
    let mut others = vec![];
    while let Some(place) = pictures.sheets.add(Id::new(others.len()), LARGEST) {
        others.push(place.sheet);
    }
    // A new one stays as it is then. No pass waits for it.
    let late = |pictures: &mut Pictures| pictures.find(&ctx, &font, "😂", LARGEST);
    assert_eq!(late(&mut pictures), None);
    assert!(!pictures.waiting);
    for _ in 0..20 {
        pictures.begin_pass();
        for (other, sheet) in others.iter().enumerate() {
            if *sheet > 0 {
                pictures.sheets.find(Id::new(other));
            }
        }
        pictures.end_pass();
    }
    assert_eq!(pictures.texts.len(), 1);
    let new = pictures.find(&ctx, &font, "😁", LARGEST).expect("room");
    assert_eq!(pictures.sheets.find(new).expect("a place").sheet, 0);
    assert_eq!(pictures.texts.len(), 0);
    assert_eq!(lay_over(&mut pictures), 1);
    assert!(late(&mut pictures).is_some());
}

/// Reads the font of this computer, if it has one.
#[test]
fn the_font_is_read_beside_the_first_frames() {
    let ctx = Context::default();
    install(&ctx);
    let begun = std::time::Instant::now();
    while !settled(&ctx) {
        assert!(begun.elapsed().as_secs() < 20, "no answer");
        std::thread::yield_now();
    }
}
