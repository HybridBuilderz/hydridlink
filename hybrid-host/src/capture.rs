//! DXGI Desktop Duplication capture.
//!
//! Captures the desktop (including borderless-windowed games) straight
//! into a GPU texture. Frames stay in video memory: nothing is copied
//! to system RAM here. The encoder consumes the texture directly.

use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::{
    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::d3d::D3DDevice;

/// A captured frame handed downstream. The texture is GPU memory.
pub struct CapturedFrame {
    pub texture: ID3D11Texture2D,
    pub acquired: Instant,
    /// Time (100ns units) between the last two presents. `None` on the
    /// first frame or pointer-only frames.
    pub present_interval: Option<i64>,
}

/// Commands sent from the main loop to the capture thread.
pub enum CaptureCommand {
    Stop,
}

pub struct CaptureConfig {
    /// Target monitor, indexed into the OS output list.
    pub output_index: u32,
    /// Max time to wait for a new frame before waking to check commands.
    pub timeout: Duration,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self { output_index: 0, timeout: Duration::from_millis(100) }
    }
}

/// Spawns the capture thread. Returns a receiver of captured GPU frames
/// and a sender for control commands.
pub fn spawn(
    config: CaptureConfig,
    gpu: D3DDevice,
) -> (Receiver<CapturedFrame>, Sender<CaptureCommand>, std::thread::JoinHandle<()>) {
    let (frame_tx, frame_rx) = std::sync::mpsc::channel();
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("hybrid-capture".into())
        .spawn(move || run_capture(config, gpu, frame_tx, cmd_rx))
        .expect("spawn capture thread");
    (frame_rx, cmd_tx, handle)
}

fn run_capture(
    config: CaptureConfig,
    gpu: D3DDevice,
    frame_tx: Sender<CapturedFrame>,
    cmd_rx: Receiver<CaptureCommand>,
) {
    // COM must be initialised on every thread that touches DXGI/D3D.
    unsafe {
        // S_FALSE (already initialised) also counts as success.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut access_lost_total = 0u32;
    // The OS invalidates duplication sessions on resolution changes and
    // fullscreen mode switches; rebuild the session and continue.
    while !handle_capture_session(&config, &gpu, &frame_tx, &cmd_rx, &mut access_lost_total) {
        // Loop again: the session was lost, rebuild it.
    }

    unsafe { CoUninitialize() };
}

/// Runs one duplication session. Returns `true` when the caller should
/// stop (Stop command or channel closed), `false` when the session was
/// lost and must be rebuilt.
fn handle_capture_session(
    config: &CaptureConfig,
    gpu: &D3DDevice,
    frame_tx: &Sender<CapturedFrame>,
    cmd_rx: &Receiver<CaptureCommand>,
    access_lost_total: &mut u32,
) -> bool {
    let dupl = match create_duplication(&gpu.device, config.output_index) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[capture] fatal: DuplicateOutput failed: {e}");
            return true;
        }
    };

    let mut last_present: Option<i64> = None;

    loop {
        // Non-blocking command check.
        match cmd_rx.try_recv() {
            Ok(CaptureCommand::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => return true,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let timeout_ms = config.timeout.as_millis().min(u32::MAX as u128) as u32;

        let result = unsafe {
            dupl.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource)
        };

        let hr = match result {
            Ok(()) => windows::Win32::Foundation::S_OK,
            Err(e) => e.code(),
        };        if hr == DXGI_ERROR_WAIT_TIMEOUT {
            continue;
        }
        if hr == DXGI_ERROR_ACCESS_LOST {
            *access_lost_total += 1;
            eprintln!(
                "[capture] access lost (session invalidated, rebuilding...)"
            );
            return false;
        }
        if hr.is_err() {
            eprintln!("[capture] AcquireNextFrame failed: {hr:?}");
            return true;
        }

        // The OS hands us the updated desktop image as a GPU texture.
        let texture: ID3D11Texture2D = match resource.and_then(|r| r.cast().ok()) {
            Some(t) => t,
            None => {
                unsafe {
                    let _ = dupl.ReleaseFrame();
                }
                continue;
            }
        };

        let present_time = frame_info.LastPresentTime;
        let present_interval = last_present.map(|p| present_time - p);
        if present_time != 0 {
            last_present = Some(present_time);
        }

        let frame = CapturedFrame {
            texture,
            acquired: Instant::now(),
            present_interval,
        };

        // Hand the frame downstream. The receiver owns the texture; the
        // synchronous `send` blocks until the encoder takes it, which
        // gives us backpressure for free.
        if frame_tx.send(frame).is_err() {
            unsafe {
                let _ = dupl.ReleaseFrame();
            }
            return true;
        }
        // The receiver holds the texture; the duplication frame is
        // released so capture can continue immediately.
        unsafe {
            let _ = dupl.ReleaseFrame();
        }
    }
}

fn create_duplication(
    device: &ID3D11Device,
    output_index: u32,
) -> windows::core::Result<IDXGIOutputDuplication> {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter = unsafe { dxgi_device.GetAdapter()? };
    let output = unsafe { adapter.EnumOutputs(output_index)? };
    let output1: IDXGIOutput1 = output.cast()?;
    unsafe { output1.DuplicateOutput(device) }
}
