//! HYBRID HOST --- gaming PC capture software (vertical slice, step 1).
//!
//! Captures the desktop into a GPU texture via DXGI Desktop
//! Duplication and prints live frame statistics. No encoding yet.

mod capture;
mod stats;

use std::time::Duration;

use capture::{CaptureConfig, CaptureCommand};
use stats::RateCounter;

fn main() {
    let config = CaptureConfig::default();
    println!("[main] starting capture (output {}, timeout {:?})",
        config.output_index, config.timeout);
    println!("[main] press Ctrl+C to stop");

    let (frame_rx, cmd_tx, handle) = capture::spawn(config);

    let mut counter = RateCounter::default();
    loop {
        // Drain frames as fast as they arrive; the encoder will consume
        // them in a later step. For now frames are dropped immediately,
        // which releases the duplication session each time.
        match frame_rx.recv_timeout(Duration::from_secs(1)) {
            Ok(frame) => {
                let latency = frame.acquired.elapsed();
                let present = frame.present_interval;
                drop(frame);
                if counter.tick(present, latency) {
                    counter.report();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // No frame this second: screen is static, capture is idle.
                counter.report_zero();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let _ = cmd_tx.send(CaptureCommand::Stop);
    let _ = handle.join();
    println!("[main] capture stopped");
}
