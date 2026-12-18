//! Frame statistics with a one-second reporting cadence.

use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct RateCounter {
    frames: u64,
    updated: u64,
    window_start: Option<Instant>,
    /// Exponential moving averages, in milliseconds.
    present_ms: f32,
    capture_ms: f32,
}

impl RateCounter {
    /// Record one captured frame. Returns `true` once per second,
    /// signalling that `report()` should be called.
    pub fn tick(&mut self, present_interval: Option<i64>, capture_latency: Duration) -> bool {
        self.frames += 1;
        if present_interval.is_some() {
            self.updated += 1;
        }
        if let Some(p) = present_interval {
            self.present_ms = ema(self.present_ms, p as f32 / 10_000.0);
        }
        self.capture_ms = ema(
            self.capture_ms,
            capture_latency.as_secs_f64() as f32 * 1000.0,
        );

        let start = *self.window_start.get_or_insert_with(Instant::now);
        start.elapsed() >= Duration::from_secs(1)
    }

    /// Print and reset the one-second window.
    pub fn report(&mut self) {
        let elapsed = self
            .window_start
            .map(|s| s.elapsed())
            .unwrap_or(Duration::from_secs(1));
        let fps = self.frames as f32 / elapsed.as_secs_f32().max(0.001);
        println!(
            "[stats] fps={:5.1} updated={:5} present_avg={:6.2}ms capture_avg={:6.2}ms",
            fps, self.updated, self.present_ms, self.capture_ms
        );
        self.frames = 0;
        self.updated = 0;
        self.window_start = Some(Instant::now());
    }

    /// Report an idle second (static screen, no frames).
    pub fn report_zero(&mut self) {
        println!("[stats] fps=  0.0 (idle — no screen updates)");
        self.window_start = Some(Instant::now());
        self.frames = 0;
        self.updated = 0;
    }
}

fn ema(prev: f32, sample: f32) -> f32 {
    if prev == 0.0 {
        sample
    } else {
        prev + 0.05 * (sample - prev)
    }
}
