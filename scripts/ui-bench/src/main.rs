//! Matched Clarity desktop workloads for egui and GPUI on Windows.
//! Usage and measurement boundaries are in docs/UI-BENCHMARK.md.
mod immediate;
mod readback;
mod scene;
mod views;

use image::RgbaImage;
use scene::{HEIGHT, Scene, Video, WIDTH};
use std::{
    fs::File,
    io::{BufWriter, Write},
    ops::Range,
    path::PathBuf,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Driver {
    Egui,
    Gpui,
    GpuiCached,
    EguiPartial,
}

struct Capture {
    // Includes the framework's image upload API returning. GPU work can be pending.
    staged: Instant,
    image: RgbaImage,
}

struct Run {
    dir: PathBuf,
    quick: bool,
    scale: f32,
    raw: BufWriter<File>,
    summary: BufWriter<File>,
}

fn percentile(sorted: &[u128], q: usize) -> u128 {
    sorted[(sorted.len() * q).div_ceil(100) - 1]
}

/// Warm-up and measurement follow one trace so the first timed frame is a normal update.
fn frame_ranges(quick: bool, read: bool) -> (Range<usize>, Range<usize>) {
    let (warm, count) = match (quick, read) {
        (true, _) => (3, 8),
        (false, true) => (40, 240),
        (false, false) => (200, 1200),
    };
    (0..warm, warm..warm + count)
}

impl Run {
    fn record(&mut self, scene: Scene, driver: Driver, phase: &str, samples: &mut [u128]) {
        for (i, ns) in samples.iter().enumerate() {
            writeln!(self.raw, "{scene:?},{driver:?},{phase},{i},{ns}").unwrap();
        }
        samples.sort_unstable();
        let p = |q| percentile(samples, q);
        let over = |hz| samples.iter().filter(|&&t| t * hz > 1_000_000_000).count();
        let row = format!(
            "{scene:?},{driver:?},{phase},{},{},{},{},{},{}",
            samples.len(),
            p(50),
            p(95),
            p(99),
            over(120_u128),
            over(60_u128)
        );
        println!("{row}");
        writeln!(self.summary, "{row}").unwrap();
    }

    fn screenshot(&self, scene: Scene, driver: Driver, n: usize) -> PathBuf {
        self.dir.join(format!("{scene:?}-{driver:?}-{n}.png"))
    }

    fn validate(&self) {
        for scene in Scene::ALL {
            let second = if scene == Scene::Reflow { 112 } else { 1 };
            let load = |driver, n| image::open(self.screenshot(scene, driver, n)).unwrap();
            for driver in [Driver::Egui, Driver::Gpui] {
                let first = load(driver, 0);
                let next = load(driver, second);
                let unchanged = matches!(scene, Scene::Solid | Scene::Chat | Scene::Roster);
                assert_eq!(first == next, unchanged, "{scene:?} {driver:?} update");
                let variant = match driver {
                    Driver::Gpui if scene != Scene::Roster => Driver::GpuiCached,
                    Driver::Egui if scene.source_size().is_some() => Driver::EguiPartial,
                    _ => continue,
                };
                assert!(
                    first == load(variant, 0),
                    "{scene:?} {variant:?} initial image"
                );
                assert!(
                    next == load(variant, second),
                    "{scene:?} {variant:?} stale image"
                );
            }
        }
    }

    fn measure(
        &mut self,
        scene: Scene,
        driver: Driver,
        mut draw: impl FnMut(usize, bool) -> Option<Capture>,
    ) {
        // Finish PNG encoding before warmup so it cannot perturb the timing loop.
        for n in [0, if scene == Scene::Reflow { 112 } else { 1 }] {
            draw(n, true)
                .unwrap()
                .image
                .save(self.screenshot(scene, driver, n))
                .unwrap();
        }
        // End-to-end samples first: never drop an atlas update before rendering it.
        for read in [true, false] {
            // A GPUI image is uploaded in draw. egui queues its upload for the
            // renderer. Comparing preparation alone would omit one upload.
            if !read && scene.source_size().is_some() {
                continue;
            }
            let phase = if read { "readback" } else { "prepare" };
            let (warm, timed) = frame_ranges(self.quick, read);
            for i in warm {
                draw(i, read);
            }
            let mut samples = Vec::with_capacity(timed.len());
            let mut staged = Vec::with_capacity(timed.len());
            for n in timed {
                let start = Instant::now();
                let capture = draw(n, read);
                samples.push(start.elapsed().as_nanos());
                if let Some(Capture { image, staged: at }) = capture {
                    let px = |v: u32| (v as f32 * self.scale).round() as u32;
                    assert_eq!(image.dimensions(), (px(WIDTH), px(HEIGHT)));
                    if scene.source_size().is_some() {
                        staged.push((at - start).as_nanos());
                        let pixel = image.get_pixel(px(700), px(390)).0;
                        assert!(
                            pixel
                                .iter()
                                .zip(Video::COLORS[n % 2])
                                .all(|(&a, b)| a.abs_diff(b) <= 2),
                            "{driver:?} {scene:?} stale or incorrect image at {n}: {pixel:?}"
                        );
                    }
                }
            }
            self.record(scene, driver, phase, &mut samples);
            if !staged.is_empty() {
                self.record(scene, driver, "stage", &mut staged);
            }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("provide a new output directory"));
    let mut reverse = false;
    let mut quick = false;
    for arg in args {
        match arg.as_str() {
            "--quick" => quick = true,
            "--reverse" => reverse = true,
            _ => panic!("unknown argument {arg}"),
        }
    }
    std::fs::create_dir(&dir).unwrap();
    views::launch(move |handle, cx, scale, gpu| {
        let mut target = pollster::block_on(readback::Target::new(scale, &gpu));
        std::fs::write(
            dir.join("run.txt"),
            format!(
                "gpu={gpu}\nscale={scale}\nwgpu={:?}\ngpui=D3D11\nreverse={reverse}\nquick={quick}\n",
                target.backend
            ),
        )
        .unwrap();
        let csv = |name| BufWriter::new(File::create(dir.join(name)).unwrap());
        let mut run = Run {
            raw: csv("samples.csv"),
            summary: csv("summary.csv"),
            dir,
            quick,
            scale,
        };
        writeln!(run.raw, "scene,driver,phase,index,ns").unwrap();
        writeln!(
            run.summary,
            "scene,driver,phase,n,p50_ns,p95_ns,p99_ns,over_120hz,over_60hz"
        )
        .unwrap();
        let mut scenes = Scene::ALL;
        let mut drivers = [
            Driver::Egui,
            Driver::Gpui,
            Driver::GpuiCached,
            Driver::EguiPartial,
        ];
        if reverse {
            scenes.reverse();
            drivers.reverse();
        }
        for scene in scenes {
            let video = scene.source_size().map(Video::new);
            for driver in drivers {
                match driver {
                    Driver::GpuiCached if scene == Scene::Roster => continue,
                    Driver::EguiPartial if video.is_none() => continue,
                    Driver::Egui | Driver::EguiPartial => {
                        let mut ui = immediate::Egui::new(
                            &mut target,
                            scene,
                            scale,
                            video.as_ref(),
                            driver == Driver::EguiPartial,
                        );
                        run.measure(scene, driver, |n, read| ui.frame(n, read));
                    }
                    Driver::Gpui | Driver::GpuiCached => {
                        let draw = views::fixture(
                            handle,
                            cx,
                            scene,
                            video.as_ref(),
                            driver == Driver::GpuiCached,
                        );
                        run.measure(scene, driver, draw);
                    }
                }
            }
        }
        run.validate();
        run.raw.flush().unwrap();
        run.summary.flush().unwrap();
        println!("Validated all reference images.");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_includes_the_tail() {
        let data = (1..=200).collect::<Vec<_>>();
        assert_eq!(percentile(&data, 50), 100);
        assert_eq!(percentile(&data, 95), 190);
        assert_eq!(percentile(&data, 99), 198);
        assert_eq!(percentile(&data[..3], 95), 3);
    }

    #[test]
    fn first_timed_frame_continues_scrolling_and_alternating_video_after_warmup() {
        for (quick, read, warmup, count) in [
            (true, true, 3, 8),
            (true, false, 3, 8),
            (false, true, 40, 240),
            (false, false, 200, 1200),
        ] {
            let (warm, timed) = frame_ranges(quick, read);
            assert_eq!((warm.len(), timed.len()), (warmup, count));
            let last = warm.end - 1;
            let first = timed.start;
            assert_eq!(first, last + 1);
            assert_eq!(
                Scene::Scroll
                    .chat(last)
                    .first
                    .abs_diff(Scene::Scroll.chat(first).first),
                1
            );
            assert_ne!(Video::COLORS[last % 2], Video::COLORS[first % 2]);
        }
    }

    #[test]
    fn scroll_stays_inside_the_history_and_reverses_at_each_end() {
        let first = |n| Scene::Scroll.chat(n).first;
        assert_eq!((first(0), first(188), first(376)), (188, 0, 188));
        for n in 1..1200 {
            assert!(first(n) + 12 <= 200);
            assert_eq!(first(n).abs_diff(first(n - 1)), 1);
        }
    }

    #[test]
    fn reflow_changes_only_the_width() {
        let wide = Scene::Reflow.chat(0);
        let narrow = Scene::Reflow.chat(112);
        assert_eq!(wide.wrap, Some(848.));
        assert_eq!(narrow.wrap, Some(400.));
        assert_eq!(wide.wrap, Scene::Reflow.chat(224).wrap);
        assert!(wide.rows().eq(narrow.rows()));
        assert_eq!(wide.rows().count(), 6);
    }
}
