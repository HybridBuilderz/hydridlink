//! HYBRID HOST --- gaming PC capture software (vertical slice, step 2).
//!
//! DXGI Desktop Duplication capture -> H.264 encode -> stats.
//! The software encoder is the development-machine path; NVENC is the
//! production path on the gaming PC.

mod capture;
mod d3d;
mod download;
mod encoder;
mod stats;

use std::sync::mpsc;
use std::time::{Duration, Instant};

use capture::CaptureConfig;
use d3d::D3DDevice;
use encoder::{EncoderConfig, SoftwareEncoder};
use stats::RateCounter;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

fn main() {
    let cap_config = CaptureConfig::default();
    let enc_config = EncoderConfig::default();

    println!("[main] starting pipeline (encoder: software/openh264)");
    println!(
        "[main] target: {}x{} @ {}fps, {} kbps",
        enc_config.width,
        enc_config.height,
        enc_config.fps,
        enc_config.bitrate_bps / 1000
    );
    println!("[main] press Ctrl+C to stop");

    let gpu = match D3DDevice::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("[main] fatal: {e}");
            return;
        }
    };

    let (frame_rx, cmd_tx, cap_handle) = capture::spawn(cap_config, gpu.clone());

    // Encode thread: receives GPU textures, downloads BGRA, encodes.
    let enc_handle = std::thread::Builder::new()
        .name("hybrid-encode".into())
        .spawn(move || {
            let gpu = gpu.clone();
            let mut enc: Box<dyn encoder::FrameEncoder> = match SoftwareEncoder::new(&enc_config) {
                Ok(e) => Box::new(e),
                Err(e) => {
                    eprintln!("[encode] init failed: {e}");
                    return;
                }
            };
            let mut counter = RateCounter::default();
            let mut bytes_total = 0u64;
            let start = Instant::now();

            loop {
                match frame_rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(frame) => {
                        let t0 = Instant::now();
                        let bgra = match download::download_bgra(
                            &gpu.device,
                            &gpu.context,
                            &frame.texture,
                        ) {
                            Ok(b) => b,
                            Err(e) => {
                                eprintln!("[download] {e}");
                                continue;
                            }
                        };
                        let dl = t0.elapsed();
                        let t1 = Instant::now();
                        let packets = match enc.encode_bgra(&bgra, frame.acquired) {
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

                        let _ = dl;
                        let _ = enc_time;

                        if counter.tick(frame.present_interval, dl + enc_time) {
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
                    Err(mpsc::RecvTimeoutError::Timeout) => counter.report_zero(),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .expect("spawn encode thread");

    // Block until Ctrl+C.
    let (tx, rx) = mpsc::channel::<()>();
    set_ctrl_handler(move || {
        let _ = tx.send(());
    });
    rx.recv().ok();
    let _ = cmd_tx.send(capture::CaptureCommand::Stop);
    let _ = enc_handle.join();
    let _ = cap_handle.join();

    println!("[main] stopped");
}

/// Install a console Ctrl+C / close handler.
fn set_ctrl_handler<F: Fn() + Send + 'static>(on_ctrl: F) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::Console::SetConsoleCtrlHandler;

    static HANDLER: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);
    static CALLED: AtomicBool = AtomicBool::new(false);

    *HANDLER.lock().unwrap() = Some(Box::new(on_ctrl));

    unsafe extern "system" fn handler(_ctrl_type: u32) -> BOOL {
        // Console control handlers can fire more than once; guard.
        if CALLED.swap(true, Ordering::SeqCst) {
            return BOOL::from(true);
        }
        if let Ok(mut guard) = HANDLER.lock() {
            if let Some(f) = guard.as_ref() {
                f();
            }
        }
        BOOL::from(true)
    }

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(handler), None);
    }
}
