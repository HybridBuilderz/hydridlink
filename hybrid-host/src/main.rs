//! HYBRID HOST --- gaming PC capture software.
//!
//! DXGI Desktop Duplication capture -> H.264 encode -> stats.
//!
//! Robustness model:
//! - Worker threads never abort the process: panics are caught and
//!   reported through event channels.
//! - The main loop is a supervisor: it watches worker events and
//!   forces a clean shutdown when any worker dies or Ctrl+C fires.
//! - The frame queue is bounded (drop-oldest) so a slow encoder can
//!   never exhaust memory or let latency grow without bound.
//! - The encoder is re-created automatically when the captured frame
//!   size changes (resolution switch), instead of failing every frame.

mod capture;
mod d3d;
mod download;
mod encoder;
mod stats;

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use capture::{CaptureCommand, CaptureEvent};
use d3d::D3DDevice;
use encoder::{EncoderConfig, FrameEncoder, SoftwareEncoder};
use stats::RateCounter;

#[derive(Debug)]
enum AppEvent {
    Capture(CaptureEvent),
    EncoderFatal(String),
    EncoderReady { width: u32, height: u32 },
    Stop,
}

fn main() {
    let cap_config = capture::CaptureConfig::default();
    let enc_config = EncoderConfig::default();

    println!("[main] starting pipeline (encoder: software/openh264)");
    println!("[main] press Ctrl+C to stop");

    let gpu = match D3DDevice::new() {
        Ok(g) => Arc::new(g),
        Err(e) => {
            eprintln!("[main] fatal: {e}");
            std::process::exit(1);
        }
    };

    let (event_tx, event_rx) = mpsc::channel::<AppEvent>();
    set_ctrl_handler({
        let event_tx = event_tx.clone();
        move || {
            let _ = event_tx.send(AppEvent::Stop);
        }
    });

    let (frame_rx, cap_event_rx, cmd_tx, cap_handle) = capture::spawn(cap_config, gpu.clone());

    // Forward capture events into the unified event stream.
    std::thread::Builder::new()
        .name("hybrid-capture-events".into())
        .spawn({
            let event_tx = event_tx.clone();
            move || {
                while let Ok(ev) = cap_event_rx.recv() {
                    if event_tx.send(AppEvent::Capture(ev)).is_err() {
                        break;
                    }
                }
            }
        })
        .ok();

    // Encode thread: receives GPU textures, downloads BGRA, encodes.
    let enc_handle = spawn_encoder(gpu.clone(), frame_rx, enc_config, event_tx.clone());

    // Supervise.
    let start = Instant::now();
    let mut _stopping = false;
    loop {
        match event_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(AppEvent::Stop) | Err(RecvTimeoutError::Disconnected) => {
                println!("[main] stop requested");
                _stopping = true;
                break;
            }
            Ok(AppEvent::Capture(CaptureEvent::Started { width, height })) => {
                println!("[main] capture started: {width}x{height}");
            }
            Ok(AppEvent::Capture(CaptureEvent::SessionLost)) => {
                println!("[main] capture session lost; rebuilding");
            }
            Ok(AppEvent::Capture(CaptureEvent::Recovered)) => {
                println!("[main] capture session recovered");
            }
            Ok(AppEvent::Capture(CaptureEvent::Fatal(e))) | Ok(AppEvent::EncoderFatal(e)) => {
                eprintln!("[main] worker fatal: {e}");
                _stopping = true;
                break;
            }
            Ok(AppEvent::EncoderReady { width, height }) => {
                println!("[main] encoder ready: {width}x{height}");
            }
            Err(RecvTimeoutError::Timeout) => {
                // Check that both workers are still alive.
                if cap_handle.is_finished() || enc_handle.is_finished() {
                    eprintln!("[main] worker thread exited unexpectedly");
                    _stopping = true;
                    break;
                }
            }
        }
    }

    // Orderly shutdown: tell capture to stop, wait briefly, then exit.
    let _ = cmd_tx.send(CaptureCommand::Stop);
    for _ in 0..40 {
        if cap_handle.is_finished() && enc_handle.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !cap_handle.is_finished() || !enc_handle.is_finished() {
        eprintln!("[main] workers did not stop in time; forcing exit");
    }
    println!("[main] stopped (ran {:.1}s)", start.elapsed().as_secs_f32());
}

/// Install a console Ctrl+C / close handler. The OS may call the
/// handler on any thread, possibly more than once.
fn set_ctrl_handler<F: Fn() + Send + 'static>(on_ctrl: F) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::Console::SetConsoleCtrlHandler;

    static HANDLER: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);
    static CALLED: AtomicBool = AtomicBool::new(false);

    // Recover from poisoning: the slot is just a cached closure.
    match HANDLER.lock() {
        Ok(mut guard) => *guard = Some(Box::new(on_ctrl)),
        Err(poisoned) => {
            *poisoned.into_inner() = Some(Box::new(on_ctrl));
        }
    }

    unsafe extern "system" fn handler(_ctrl_type: u32) -> BOOL {
        // Guard against duplicate delivery.
        if CALLED.swap(true, Ordering::SeqCst) {
            return BOOL::from(true);
        }
        let guard = match HANDLER.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(f) = guard.as_ref() {
            f();
        }
        BOOL::from(true)
    }

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(handler), None);
    }
}

fn spawn_encoder(
    gpu: Arc<D3DDevice>,
    frame_rx: Receiver<capture::CapturedFrame>,
    config: EncoderConfig,
    events: mpsc::Sender<AppEvent>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("hybrid-encode".into())
        .spawn(move || {
            // Contain panics: report, don't abort.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_encoder(&gpu, frame_rx, &config, &events);
            }));
            if result.is_err() {
                let _ = events.send(AppEvent::EncoderFatal("encoder panic".into()));
            }
        })
        .expect("spawn encode thread")
}

fn run_encoder(
    gpu: &D3DDevice,
    frame_rx: Receiver<capture::CapturedFrame>,
    base_config: &EncoderConfig,
    events: &Sender<AppEvent>,
) {
    let mut counter = RateCounter::default();
    let mut bytes_total = 0u64;
    let start = Instant::now();
    let downloader = download::Downloader::new();

    // The encoder is created lazily at the real captured size and is
    // rebuilt whenever that size changes.
    let mut enc: Option<(u32, u32, Box<dyn FrameEncoder>)> = None;

    loop {
        match frame_rx.recv_timeout(Duration::from_secs(1)) {
            Ok(frame) => {
                // (Re)create the encoder when the frame size changes.
                let need_new = match &enc {
                    None => true,
                    Some((w, h, _)) => *w != frame.width || *h != frame.height,
                };
                if need_new {
                    let mut cfg = base_config.clone();
                    // H.264 needs even dimensions.
                    cfg.width = frame.width & !1;
                    cfg.height = frame.height & !1;
                    if cfg.width == 0 || cfg.height == 0 {
                        eprintln!(
                            "[encode] captured frame has invalid size {}x{}",
                            frame.width, frame.height
                        );
                        continue;
                    }
                    match SoftwareEncoder::new(&cfg) {
                        Ok(e) => {
                            println!("[encode] encoder created: {}x{}", cfg.width, cfg.height);
                            let _ = events.send(AppEvent::EncoderReady {
                                width: cfg.width,
                                height: cfg.height,
                            });
                            enc = Some((cfg.width, cfg.height, Box::new(e)));
                        }
                        Err(e) => {
                            let _ = events.send(AppEvent::EncoderFatal(format!(
                                "cannot create encoder: {e}"
                            )));
                            return;
                        }
                    }
                }

                let (_, _, encoder) = enc.as_mut().unwrap();

                let bgra = match downloader.download_bgra(
                    gpu,
                    &frame.texture,
                    frame.width,
                    frame.height,
                ) {
                    Ok(b) => b,
                    Err(e) => {
                        eprintln!("[download] {e}");
                        continue;
                    }
                };
                let t1 = Instant::now();
                let packets = match encoder.encode_bgra(&bgra, frame.acquired) {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("[encode] {e}");
                        continue;
                    }
                };
                let enc_time = t1.elapsed();
                for p in &packets {
                    bytes_total += p.data.len() as u64;
                }

                if counter.tick(frame.present_interval, enc_time) {
                    counter.report();
                    let elapsed = start.elapsed().as_secs_f64().max(0.001);
                    let mbps = bytes_total as f64 * 8.0 / 1_000_000.0 / elapsed;
                    println!(
                        "[encode] total={:.2} MB  avg={:.2} Mbps",
                        bytes_total as f64 / 1_048_576.0,
                        mbps
                    );
                }
            }
            Err(RecvTimeoutError::Timeout) => counter.report_zero(),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}
