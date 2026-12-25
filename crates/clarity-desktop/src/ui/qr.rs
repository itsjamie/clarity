//! A code for the camera of another device.

use clarity_protocol::qr::Code;
use egui::{Color32, Mesh, Pos2, Rect, Response, Sense, Ui, Vec2, WidgetInfo, WidgetType, vec2};

use crate::theme::CARD_RADIUS;

/// A camera needs this much white around the code, counted in its squares.
const BORDER: usize = 4;
/// How wide the code itself is, or a little more.
const WIDTH: f32 = 200.0;
const DARK: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);

/// A QR code in the middle of a white card, the same in every theme. The card has this `side`, or
/// more if the code needs it. `label` says what it is for: "QR code for linking a device".
///
/// Each square of the code is a whole number of pixels of the display, so all edges are sharp.
pub fn qr_card(ui: &mut Ui, code: &Code, side: f32, label: &str) -> Response {
    let scale = ui.ctx().pixels_per_point();
    let across = code.rows.len();
    let square = (WIDTH * scale / across as f32).ceil();
    // The card may begin within a pixel, which moves the code by a part of one.
    let least = (square * (across + 2 * BORDER) as f32 + 1.0) / scale;
    let (card, response) = ui.allocate_exact_size(Vec2::splat(side.max(least)), Sense::hover());
    ui.painter().rect_filled(card, CARD_RADIUS, Color32::WHITE);
    let half = square * across as f32 / 2.0;
    let left_top = (card.center() * scale - Vec2::splat(half)).round();
    let corner = |column: usize, row: usize| -> Pos2 {
        (left_top + square * vec2(column as f32, row as f32)) / scale
    };
    let mut dark = Mesh::default();
    for (row, squares) in code.rows.iter().enumerate() {
        let mut column = 0;
        for run in squares.chunk_by(|one, next| one == next) {
            let start = column;
            column += run.len();
            if run[0] {
                let run = Rect::from_min_max(corner(start, row), corner(column, row + 1));
                dark.add_colored_rect(run, DARK);
            }
        }
    }
    ui.painter().add(dark);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, label));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::Bench;
    use serde_json::Value;

    /// The examples that the encoder of the browser is tested with, too.
    const EXAMPLES: &str = include_str!("../../../../web/src/generated/qr-examples.json");
    const LABEL: &str = "QR code for linking a device";

    /// Reads the code back from what is on the display, and says how large a square is there. It
    /// takes that from the corner, which is dark for seven squares.
    fn read(bench: &Bench<Code>) -> (Vec<Vec<bool>>, f32) {
        let dark = bench.mosaic().into_iter().map(|(place, color)| {
            assert_eq!(color, DARK);
            let place = place * bench.scale;
            let whole = Rect::from_min_max(place.min.round(), place.max.round());
            for (at, pixel) in [(place.min, whole.min), (place.max, whole.max)] {
                assert!(at.distance(pixel) < 0.01, "{place} ends within a pixel");
            }
            whole
        });
        let dark: Vec<Rect> = dark.collect();
        let code = dark.iter().copied().reduce(Rect::union).expect("a code");
        let square = dark[0].width() / 7.0;
        let across = (code.width() / square) as usize;
        let mut rows = vec![vec![false; across]; across];
        for run in dark {
            let from = (run.min - code.min) / square;
            assert_eq!(run.height(), square);
            for column in 0..(run.width() / square) as usize {
                rows[from.y as usize][from.x as usize + column] = true;
            }
        }
        let card = bench
            .boxes()
            .into_iter()
            .rfind(|card| card.fill == Color32::WHITE);
        let card = card.expect("a white card").rect * bench.scale;
        let border = BORDER as f32 * square;
        assert!(
            card.contains_rect(code.expand(border - 0.01)),
            "{code} in {card}"
        );
        (rows, square / bench.scale)
    }

    #[test]
    fn a_camera_reads_the_code_from_the_display_at_every_scale() {
        let examples: Vec<Value> = serde_json::from_str(EXAMPLES).unwrap();
        let encode = |text: &str| clarity_protocol::qr::encode(text.as_bytes()).unwrap();
        let mut bench = Bench::sized(vec2(400.0, 400.0), encode(""), |ui, code| {
            // Not at a whole pixel.
            ui.add_space(3.3);
            ui.horizontal(|ui| {
                ui.add_space(7.7);
                qr_card(ui, code, 288.0, LABEL);
            });
        });
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            bench.scale = scale;
            for example in &examples {
                let text = example["text"].as_str().unwrap();
                let row = |row: &Value| row.as_str().unwrap().chars().map(|c| c == '1').collect();
                let rows: Vec<Vec<bool>> = example["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(row)
                    .collect();
                bench.state = encode(text);
                bench.step(vec![]);
                let (read, square) = read(&bench);
                assert_eq!(read, rows, "{text} at {scale}");
                let wide = square * rows.len() as f32;
                assert!((200.0..250.0).contains(&wide), "{wide} at {scale}");
                // Every link has room in it.
                let card = bench.get(LABEL).rect.width();
                assert!(card < 288.5 || !text.contains('#'), "{card} at {scale}");
            }
        }
    }
}
