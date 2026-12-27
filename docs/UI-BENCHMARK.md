# Clarity desktop UI benchmarks

**Keep egui for the desktop.** GPUI handled changing right-aligned labels particularly well. Across all six primary runs, Clarity's current helper won with steady labels and GPUI won when label widths changed on every frame. The largest median gap between GPUI and the helper was about 25 µs for all 12 rows. The egui prototypes prepared the matched chat and call screens faster.

The more useful targets are [chat height invalidation](../crates/clarity-desktop/src/channel_scroll.rs) during resize and [video texture updates](../crates/clarity-desktop/src/ui/motion.rs). Test width changes with long histories and compare texture reuse on a live share before shipping changes.

## Reading the numbers

Measured 26 December 2026 on Windows 11 Pro build 26300.10251, Ryzen 9 9950X3D and GeForce RTX 5090 with NVIDIA driver 617.14 at 150% scale. Release builds used Rust 1.101.0, thin LTO and one codegen unit. Clarity used a source snapshot of `867013f472927feabd90d3239d1041b56697e368` with the test harness applied to keep concurrent work out of the baseline. The comparison used egui/eframe 0.36.1, wgpu 30.0.0 and Zed GPUI 0.3.0. GPUI is confined to the isolated [benchmark crate](../scripts/ui-bench/Cargo.toml).

The layout, screen and desktop tables use the six primary runs. Times are per requested frame. Lower is faster. The app results cover UI preparation. The paired tests also measure an offscreen render and synchronous copy back to CPU memory. Neither measures live call FPS. Each number is the median of the corresponding per-run percentile. Within each run, percentiles use nearest rank. Even-numbered trials reverse the order of the matched workloads and implementations. The desktop test runs separately in a fixed order. Other builds were active during some trials, so use the ranges and repeated comparisons to judge small gaps.

| Measurements | Runs | Warm-up → timed frames per case | Trial data |
| --- | ---: | ---: | --- |
| Clarity desktop and layout helper | 6 | 60 → 600 | [Desktop CSV](../scripts/ui-bench/results/desktop.csv) |
| egui Vulkan and GPUI D3D11 | 6 | 200 → 1,200 prepare, 40 → 240 readback | [Primary CSV](../scripts/ui-bench/results/vulkan.csv) |
| Vulkan cross-check with load recording | 2 | Same as primary | [Paired CSV](../scripts/ui-bench/results/vulkan-repeat.csv) and [desktop CSV](../scripts/ui-bench/results/desktop-repeat.csv) |
| egui D3D12 and GPUI D3D11 | 4 + 4 | Same as primary | [Repeat](../scripts/ui-bench/results/dx12.csv) and [initial batch with concurrent builds](../scripts/ui-bench/results/dx12-contended.csv) |

The recorded paired runs restarted the input sequence at frame zero after warm-up. That made the first timed scroll jump several rows, for example from row 11 to 188 in the preparation phase. The runner now continues the sequence across that boundary. The CSVs and tables preserve the original measurements.

## The actual layout helper

The desktop test and the GPUI prototype laid out [the same 12 names and statuses](../crates/clarity-desktop/src/benchmark_rows.rs) in 600 × 52 point rows. The right column says “In call” except for one “Sharing screen” label. The changing case moves that label to the next person every frame, a deliberate stress test. Each cell shows **median / p95 in µs** for all 12 rows. The steady case forces a full redraw, so there is no separate cached GPUI result.

| Workload | Clarity `place::ends` | GPUI flex | GPUI cached rows | egui fixed anchors |
| --- | ---: | ---: | ---: | ---: |
| Steady labels | 27.4 / 31.5 | 39.5 / 54.5 | — | 9.1 / 14.8 |
| Moving label | 59.2 / 92.1 | 46.0 / 76.8 | 34.2 / 69.8 | 10.0 / 14.4 |

[`place::ends`](../crates/clarity-desktop/src/ui/place.rs) uses the previous trailing width, preserving reading order and leaving space for the leading label. Changing the width triggered two passes for every measured frame (7,200 passes for 3,600 frames). Steady labels took one. GPUI used `justify_between`, with a second version invalidating only the old and new sharer. The final column paints at known positions as a control. It omits the helper's width negotiation and truncation. For frequently changing short labels, reserve a stable width where space permits and retain the keyboard and truncation behavior.

## Matched screens

These small [paired workloads](../scripts/ui-bench/src/scene.rs) compare two implementations of the same content. The egui version chooses more coordinates directly, while GPUI performs more automatic layout. Each cell shows **median / p95 in µs** for UI preparation.

| Workload | egui | GPUI | GPUI cached |
| --- | ---: | ---: | ---: |
| Full chat redraw | 40.6 / 53.0 | 177.0 / 263.1 | 195.5 / 284.4 |
| Scroll one row | 33.5 / 51.3 | 293.6 / 387.1 | 211.6 / 275.9 |
| Update a draft | 39.5 / 68.6 | 259.8 / 351.0 | 101.5 / 149.0 |
| Reflow text | 130.8 / 189.8 | 231.5 / 339.3 | 186.8 / 268.7 |
| Change active speaker in 12 tiles | 37.9 / 63.8 | 162.8 / 201.0 | 115.4 / 165.7 |

Caching reduced GPUI's median draft update by 61% and its speaker update by 29%. It did little when the entire chat was invalidated. Across the primary and follow-up sets, egui had lower median preparation time than both GPUI versions for chat redraws, scrolling, draft and speaker changes in all 16 trials. Reflow was closer, with cached GPUI ahead in one trial. Even the largest median in this table was under 0.3 ms.

## Clarity's actual desktop

These are the app's offline screens in **milliseconds**, including tessellation. Only Clarity runs this code. Comparing these times directly with the smaller GPUI prototype would mix application work with framework cost.

| Screen and action | Median | p95 | p99 | Range of run medians |
| --- | ---: | ---: | ---: | ---: |
| Home | 0.22 | 0.35 | 0.44 | 0.18–0.26 |
| General channel | 0.27 | 0.45 | 0.56 | 0.25–0.43 |
| 200 messages, steady | 0.51 | 0.81 | 0.96 | 0.49–0.83 |
| 200 messages, wheel scroll | 0.86 | 1.70 | 2.01 | 0.75–1.27 |
| 200 messages, resize | 1.76 | 2.42 | 2.74 | 1.62–2.65 |
| 200 messages, AccessKit | 2.64 | 3.78 | 4.39 | 2.47–3.44 |
| Group call, nine peers plus self | 0.31 | 0.54 | 0.70 | 0.30–0.36 |
| Two shares, still images | 0.14 | 0.25 | 0.32 | 0.13–0.24 |

[The chat view](../crates/clarity-desktop/src/channel_view.rs) walks the history and can skip drawing distant rows when their heights are known. A width or pixel-density change clears the measurement cache. Resizing took about 3.5× the steady time. Scroll produced 5,054 passes in 3,600 frames. With AccessKit enabled the app exposes the full list, including distant messages. This was the only desktop workload with any samples above 8.33 ms (8 of 3,600). Keep that accessibility coverage when testing cache changes.

## Screen-share updates

Each cell shows **median / p95 in ms**. The Vulkan rows use the six primary trials. D3D12 rows use the four repeat trials. GPUI always uses D3D11. Stage stops when the image upload API returns. Readback includes staging, GPU rendering, synchronization and the copy back to memory.

The last column uses `set_partial([0, 0], …)` to overwrite the entire existing texture. It sends the same number of pixels. The normal path mirrors [Clarity's `Motion`](../crates/clarity-desktop/src/ui/motion.rs) and uses `set`, which [egui-wgpu 0.36.1 handles with a fresh texture](https://docs.rs/egui-wgpu/0.36.1/src/egui_wgpu/renderer.rs.html#660-717). GPUI takes an owned BGRA image, so the prototype includes a channel swap, a new image and removal of the previous atlas entry.

| Source and endpoint | egui | GPUI | GPUI cached | egui texture reuse |
| --- | ---: | ---: | ---: | ---: |
| Blank readback | 2.11 / 2.92 | 2.05 / 3.01 | 2.19 / 3.03 | — |
| 1080p stage | 1.09 / 1.57 | 1.51 / 2.01 | 1.26 / 1.85 | 1.05 / 1.47 |
| 1080p readback | 3.92 / 5.08 | 4.44 / 5.38 | 4.09 / 5.25 | 3.37 / 4.37 |
| 4K stage | 4.28 / 5.38 | 7.97 / 9.58 | 7.84 / 10.62 | 3.99 / 5.39 |
| 4K readback | 7.35 / 8.81 | 11.86 / 13.80 | 11.67 / 15.64 | 6.71 / 8.32 |
| 1080p readback, egui on D3D12 | 3.40 / 4.77 | 4.38 / 5.99 | 4.76 / 6.20 | 3.52 / 4.59 |
| 4K readback, egui on D3D12 | 6.91 / 8.65 | 12.68 / 16.28 | 16.77 / 22.62 | 7.38 / 9.65 |

The blank target already takes about 2.1 ms to read back. At 1080p the median difference between egui and cached GPUI was only 0.17 ms, smaller than the between-run variation. At 4K, egui completed the round trip sooner than either GPUI version in all six primary Vulkan trials. Its median was 7.35 ms, with individual run medians ranging from 5.99 to 9.76 ms. Cached GPUI took 11.67 ms, ranging from 10.59 to 19.21 ms.

Reusing the same-size texture reduced 4K readback time in all six primary Vulkan trials. The median fell from 7.35 to 6.71 ms. A useful next test is a real viewer with continuous frames, multiple windows and resolution changes. The current app still uses its original update method.

**Cross-checks.** Mean system CPU load during the two extra Vulkan runs was 51.6% and 53.0%. The helper still won the steady case, GPUI won the moving-label case and egui led the five matched screens. The 4K medians were 6.53 and 6.46 ms for egui and 10.26 and 10.60 ms for cached GPUI. Texture reuse reduced the egui medians to 5.64 and 5.55 ms.

At 4K, egui had a lower median than both GPUI variants in all eight D3D12 trials. Texture reuse was slower than the current egui path in three of the four D3D12 repeats. The initial D3D12 set included a build spike. Even the blank GPUI screen reached a p95 of 43 ms in trial four. That batch is listed separately above. System CPU utilization averaged 82.2%, 65.2%, 46.2% and 50.1% during the four repeat trials, including the benchmark itself. These sets cannot reliably rank Vulkan against D3D12.

## What changes with GPUI

Both frameworks can use the GPU. In Clarity, egui is the UI library, eframe supplies the native shell and wgpu handles rendering.

| Concern | Clarity today | GPUI 0.3.0 |
| --- | --- | --- |
| Building a screen | [egui](https://docs.rs/egui/0.36.1/egui/#understanding-immediate-mode) runs immediate-mode Rust code on each requested redraw. Widget responses are available as the code runs. | [GPUI](https://gpui.rs/) stores view state in entities. Render methods return styled element trees with event handlers. |
| Layout | Clarity's [placement helpers](../crates/clarity-desktop/src/ui/place.rs) manage control IDs, alignment, focus order and offscreen rows. A measurement can trigger a second pass. | Flex layout distributes space automatically. The participant list aligns the ends of each row without a Clarity-specific width cache. |
| Updating part of a screen | An idle window can sleep. A redraw runs the UI code again, using caches for text and row heights. | Entity notifications invalidate views. [Explicitly cached views](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/view.rs#L542-L578) can reuse prepaint and paint work as long as bounds and dependencies stay valid. |
| Windows graphics | wgpu picked Vulkan on this system. The second set selected D3D12. The existing motion path reuses CPU buffers. | The [D3D11 renderer](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_renderer_d3d11/src/directx_renderer.rs#L512-L595) draws the native window. The prototype creates an owned BGRA image per update. |

A port would replace the desktop shell and reimplement the [UI kit](../crates/clarity-desktop/src/ui.rs), including focus traversal, accessibility, text editing, menus, popouts and streaming textures. The existing native client and media crates could stay in place.

## Measurement boundaries

**Clarity desktop.** The [ignored test](../crates/clarity-desktop/src/frame_benchmark.rs) uses the existing offline app test window, demo profiles and Clarity fonts, with animations disabled. Time starts before drawing and ends after tessellation. It includes discarded passes. It excludes the test driver's tree inspection, the full native event loop, background services, tray, GPU submission and media. AccessKit is disabled except in the named case. The wheel trace moves 24 points per frame and reverses every 60 frames. Resize changes the window width from 1,040 to 1,280 points and back in four-point steps.

**Paired prototypes.** [egui](../scripts/ui-bench/src/immediate.rs) uses hit-tested regions and manually positioned text and shapes. [GPUI](../scripts/ui-bench/src/views.rs) uses native divs, flex, text and click handlers. Both use [the same content and trace](../scripts/ui-bench/src/scene.rs), 1,280 × 800 logical points, Space Grotesk 400 and the same GPU. Font rasterization and some line breaks differ. The prototypes omit Clarity's app logic, focus management, rich text, search, popouts and accessibility tree. Draft changes replace a string. Scrolling supplies the 12 visible rows from 200 to each renderer. Reflow changes the text column from 400 to 848 points for six paragraphs. These are deliberately smaller workloads than the desktop screens.

- **Prepare** times egui input, layout, paint and tessellation or GPUI entity updates, notifications, `Window::draw` and arena cleanup. It stops before drawing the scene to the target. GPUI can populate glyphs on this path. A full chat refresh forces all panes to redraw. The cached version reuses unchanged sidebar and body views, or caches individual participant rows and tiles, invalidating the two that change.
- **Stage** uses predecoded opaque RGBA inputs alternating every frame. It includes preparing the UI and reaching the return of the image upload API, through `egui_wgpu::Renderer::update_texture` or GPUI's draw with an owned BGRA `RenderImage`. The drivers defer different amounts of work. This timing helps locate costs within each path.
- **Readback** includes preparation, rendering, fresh staging storage, waiting for completion, a copy back to CPU memory and BGRA-to-RGBA conversion. [The wgpu path](../scripts/ui-bench/src/readback.rs) mirrors GPUI's hidden-window `render_to_image`. The 1920 × 1080 and 3840 × 2160 sources both draw into a 960 × 540 point rectangle on the same 1,920 × 1,200 output. Stage is nested inside readback. Adding them would double-count work. The empty target measures the baseline cost of this procedure.
- The runner saves two PNGs per case before warm-up, checks that changing inputs change the output and verifies pixel equality between each cached or partial-update variant and its reference. Each timed video readback must have the expected color. File writes and pixel checks are outside the timed intervals.

There is no vsync, display presentation, network, codec, audio, capture or Wayland native-video overlay in these timings. They do not establish delivered frame rate, input latency, idle power draw or sustained GPU utilization. Both renderers share a process, so its memory footprint cannot be assigned to either framework. The timings cover one high-end Windows machine. Other workloads on the desktop can affect the tails.

## Reproduce on Windows

Use the [MSVC GStreamer SDK](../README.md), Rust MSVC and a Windows SDK with `fxc.exe`. The script builds with the benchmark's own lockfile. GPUI 0.3.0 uses [`DropGuard`](https://doc.rust-lang.org/std/mem/struct.DropGuard.html), missing on Rust 1.99.1. The runner selects 1.101.0 explicitly and leaves the default toolchain alone. The main workspace still declares Rust 1.96.

Run from the repository root. Use unused output directories. The [runner](../scripts/ui-bench/run.ps1) builds both release binaries before timing, starts a hidden window on the regular Windows GPU and matches the app test scale to that window. A software adapter or adapter name mismatch fails the run.

```powershell
rustup toolchain install 1.101.0 --profile minimal --component clippy,rustfmt
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\scripts\ui-bench\run.ps1 -Trials 6 -Output target\ui-vulkan
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\scripts\ui-bench\run.ps1 -SkipDesktop -Backend dx12 -RecordCpuLoad -Trials 4 -Output target\ui-dx12
```

`-SkipDesktop -Quick -Trials 1` checks the graphics setup with eight samples. Use the full runs for timings. `-DesktopManifest` selects another checkout with the benchmark test applied. The runner writes `desktop.csv`, `matched.csv` and a `*-medians.csv` for each, with durations in nanoseconds. On English-language Windows, `-RecordCpuLoad` also records mean system-wide processor time during each paired trial, including the benchmark itself. Each trial folder includes device settings, raw paired samples, percentiles, reference images and, when requested, the desktop test log.

To analyze a saved CSV or run just the desktop test with the GStreamer environment configured, use the following commands.

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\scripts\ui-bench\summarize.ps1 -Csv .\scripts\ui-bench\results\vulkan.csv
$env:CLARITY_BENCH_SCALE = '1.5'
cargo +1.101.0 test --release --locked -p clarity-desktop --bin clarity-gui desktop_frame_costs -- --ignored --nocapture --test-threads=1
cargo +1.101.0 test --manifest-path scripts/ui-bench/Cargo.toml --release --locked
cargo +1.101.0 clippy --manifest-path scripts/ui-bench/Cargo.toml --release --locked --all-targets -- -D warnings
```
