//! Opt-in baseline using Clarity's actual screens and offline test profiles.
//! See docs/UI-BENCHMARK.md. No timing thresholds belong in the test suite.

use super::*;
use egui::{Event, MouseWheelUnit, TouchPhase};
use std::hint::black_box;

#[path = "benchmark_rows.rs"]
mod rows;

const WARM: usize = 60;
const FRAMES: usize = 600;

#[test]
#[ignore = "release performance measurement, run alone with --nocapture"]
fn desktop_frame_costs() {
    let scale: f32 = std::env::var("CLARITY_BENCH_SCALE")
        .unwrap_or_else(|_| "1".into())
        .parse()
        .expect("numeric pixels per point");
    assert!(scale.is_finite() && scale > 0.0);
    println!(
        "\nfixture,scene,workload,scale,n,ui_p50_ns,p50_ns,p95_ns,p99_ns,passes,repaint_now,over_120hz"
    );
    for workload in ["steady", "changing"] {
        let bench = Bench::sized(NORMAL, 0, |ui, frame| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (name, status) in rows::roster(*frame) {
                let (rect, _) = ui.allocate_exact_size(vec2(600.0, 52.0), egui::Sense::click());
                crate::ui::place::ends(
                    ui,
                    rect,
                    |ui| ui.label(egui::RichText::new(name).size(15.0)),
                    |ui| ui.label(egui::RichText::new(status).size(15.0)),
                );
            }
        });
        measure(bench, scale, "place.ends", workload, |frame, n| {
            if workload == "changing" {
                *frame = n;
            }
        });
    }
    for (scene, workload) in [
        ("home", "redraw"),
        ("groups.general", "redraw"),
        ("groups.chat-crowd", "redraw"),
        ("groups.chat-crowd", "scroll"),
        ("groups.chat-crowd", "resize"),
        ("groups.chat-crowd", "accesskit"),
        ("groups.call-crowd", "redraw"),
        ("groups.call-two-screens", "redraw"),
    ] {
        let mut bench = window(NORMAL);
        bench.scale = scale;
        bench.scene(scene);
        measure(bench, scale, scene, workload, |_, _| {});
    }
}

fn measure<S>(
    mut bench: Bench<S>,
    scale: f32,
    scene: &str,
    workload: &str,
    mut advance: impl FnMut(&mut S, usize),
) {
    bench.scale = scale;
    if workload != "accesskit" {
        bench.ctx.disable_accesskit();
    }
    let mut samples = Vec::with_capacity(FRAMES);
    let mut passes = 0;
    let mut repaint_now = 0;
    for n in 0..WARM + FRAMES {
        advance(&mut bench.state, n);
        let events = match workload {
            "resize" => {
                // Invalidate cached message heights at every step, like a live resize.
                bench.size.x = NORMAL.x - 4.0 * (n % 120).abs_diff(60) as f32;
                vec![]
            }
            "scroll" => vec![
                Event::PointerMoved(pos2(650.0, 380.0)),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, if n % 120 < 60 { 24.0 } else { -24.0 }),
                    phase: TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                },
            ],
            _ => vec![],
        };
        let start = Instant::now();
        let mut output = bench.draw(events);
        let ui = start.elapsed();
        let jobs = bench.ctx.tessellate(output.shapes, output.pixels_per_point);
        let elapsed = start.elapsed();
        output.textures_delta.clear();
        assert_eq!(output.pixels_per_point, scale);
        assert!(!black_box(jobs).is_empty());
        assert_eq!(
            output.platform_output.accesskit_update.is_some(),
            workload == "accesskit"
        );
        if n >= WARM {
            passes += output.platform_output.num_completed_passes;
            if output.viewport_output[&egui::ViewportId::ROOT]
                .repaint_delay
                .is_zero()
            {
                repaint_now += 1;
            }
            samples.push((ui.as_nanos(), elapsed.as_nanos()));
        }
    }
    let over_120 = samples
        .iter()
        .filter(|(_, t)| t * 120 > 1_000_000_000)
        .count();
    samples.sort_unstable_by_key(|s| s.0);
    let ui = samples[FRAMES / 2 - 1].0;
    samples.sort_unstable_by_key(|s| s.1);
    let p = |q: usize| samples[FRAMES * q / 100 - 1].1;
    println!(
        "desktop,{scene},{workload},{scale},{FRAMES},{ui},{},{},{},{passes},{repaint_now},{over_120}",
        p(50),
        p(95),
        p(99)
    );
}
