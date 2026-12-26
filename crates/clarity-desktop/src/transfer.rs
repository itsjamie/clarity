//! How far a file is that somebody sends or loads.
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering::Relaxed},
};

/// One transfer. Its worker tells, and whoever draws reads.
#[derive(Clone, Default)]
pub(super) struct Progress(Arc<AtomicU8>);

impl Progress {
    /// What the worker calls with all the bytes that have moved. A frame follows only when that
    /// makes a whole percent.
    pub fn teller(&self, ctx: &egui::Context, size: usize) -> impl Fn(usize) + Send + Sync + use<> {
        let (percent, ctx) = (self.0.clone(), ctx.clone());
        move |moved| {
            let now = (moved * 100 / size.max(1)).min(100) as u8;
            if percent.swap(now, Relaxed) != now {
                ctx.request_repaint();
            }
        }
    }

    /// "Loading… 42%". Without a number while nothing has moved.
    pub fn after(&self, words: &str) -> String {
        match self.0.load(Relaxed) {
            0 => words.to_owned(),
            percent => format!("{words} {percent}%"),
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn at(percent: u8) -> Self {
        Self(Arc::new(percent.into()))
    }
}

#[test]
fn progress_is_told_in_whole_percent() {
    let progress = Progress::default();
    let ctx = egui::Context::default();
    let tell = progress.teller(&ctx, 1000);
    assert_eq!(progress.after("Loading…"), "Loading…");
    for (moved, words) in [(9, "Loading…"), (10, "Loading… 1%"), (425, "Loading… 42%")] {
        tell(moved);
        assert_eq!(progress.after("Loading…"), words);
    }
    while ctx.has_requested_repaint() {
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
    }
    tell(429);
    assert!(!ctx.has_requested_repaint());
    tell(1000);
    assert!(ctx.has_requested_repaint());
    assert_eq!(progress.after("Loading…"), "Loading… 100%");
}
