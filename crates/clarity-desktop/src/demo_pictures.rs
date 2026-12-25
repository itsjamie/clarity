//! Pictures for made-up rooms, calls and files. They are drawn here, because a picture of a real
//! screen would show what somebody has open.

use clarity_client::VideoFrame;

/// How something looks, as RGBA.
type Draw = fn(u32, u32) -> Vec<u8>;

/// Hills under an evening sky, so a picture is easy to tell from an empty box.
pub fn picture(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let below = |line: f32, height: f32, waves: f32| {
                v > line + height * (u * waves).sin() * (u * waves * 0.37 + 1.0).cos()
            };
            let sky = |from: f32, to: f32| (from + (to - from) * v / 0.6) as u8;
            let [r, g, b] = if below(0.84, 0.04, 9.0) {
                [22, 42, 44]
            } else if below(0.7, 0.07, 7.0) {
                [36, 70, 70]
            } else if below(0.56, 0.1, 5.0) {
                [66, 104, 108]
            } else {
                [sky(52.0, 236.0), sky(66.0, 176.0), sky(108.0, 132.0)]
            };
            pixels.extend([r, g, b, 255]);
        }
    }
    pixels
}

/// The same hills with a moon that goes over them, as a GIF.
pub fn gif(width: u32, height: u32) -> Vec<u8> {
    const STEPS: u32 = 6;
    let hills = picture(width, height);
    let mut file = vec![];
    let mut film = image::codecs::gif::GifEncoder::new(&mut file);
    for step in 0..STEPS {
        let mut pixels = hills.clone();
        let along = (step as f32 + 0.5) / STEPS as f32;
        let size = width.min(height) as f32 / 10.0;
        let (x, y) = (
            along * width as f32,
            (1.4 - (along * 3.0).sin()) * height as f32 * 0.4,
        );
        for (at, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let at = at as u32;
            let away = ((at % width) as f32 - x).hypot((at / width) as f32 - y);
            if away < size {
                *pixel = [255, 236, 190, 255];
            }
        }
        let picture = image::RgbaImage::from_raw(width, height, pixels);
        let delay = image::Delay::from_numer_denom_ms(80, 1);
        let frame = image::Frame::from_parts(picture.expect("all pixels"), 0, 0, delay);
        film.encode_frame(frame).expect("room for it");
    }
    drop(film);
    file
}

/// A white page with lines of writing. Controls over it are hard to read.
pub fn document(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let line = height / 24;
    for y in 0..height {
        let row = y / line;
        // Lines end at different places, and some rows are empty.
        let ends = width * (60 + row * 37 % 30) / 100;
        let written = row > 1 && !row.is_multiple_of(5) && y % line > line / 2;
        for x in 0..width {
            let ink = written && x > width / 10 && x < ends && x / 14 % 7 != 0;
            pixels.extend(match ink {
                true => [96, 104, 120, 255],
                false => [250, 250, 252, 255],
            });
        }
    }
    pixels
}

pub fn frame((width, height): (u32, u32), draw: Draw) -> VideoFrame {
    VideoFrame {
        width,
        height,
        data: draw(width, height).into(),
    }
}

/// What the first things in a picker look like, in the shapes that windows have.
pub fn sources() -> Vec<VideoFrame> {
    vec![
        frame((640, 360), picture),
        frame((640, 360), document),
        frame((480, 360), picture),
        frame((300, 360), document),
    ]
}
